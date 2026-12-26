import 'dart:convert';
import 'dart:math';

import '../../models/sync_event.dart';
import '../utils/pairing_parser.dart';

/// Why a sync call failed. Drives retry policy and the message shown to the user.
enum SyncFailureKind {
  /// Timeout, no network, 5xx, empty/non-JSON 200: retry later with backoff.
  transient,

  /// 401/403: the shop token is not accepted, the phone must be paired again.
  reauth,

  /// 402: licence missing or expired (shown to the user, retried slowly).
  license,

  /// 409: the server refused the change (shown to the user, retried slowly).
  conflict,
}

class SyncException implements Exception {
  const SyncException(this.kind, this.message, {this.sessionRevoked = false});
  final SyncFailureKind kind;
  final String message;

  /// 401 `session_revoked`: this device was disconnected remotely.
  final bool sessionRevoked;

  @override
  String toString() => message;
}

/// Which endpoint a sync cycle talks to.
enum SyncRoute { lan, cloud, none }

/// Phone <-> shop connection state shown in the UI.
enum ConnectionKind { cloud, lan, offline, needsPairing }

/// LAN is only a fast path: prefer it when it answered within the short timeout, otherwise use the
/// cloud server. [none] means nothing is configured at all.
SyncRoute chooseRoute({
  required String lanUrl,
  required String cloudUrl,
  required bool lanReachable,
}) {
  if (lanUrl.trim().isNotEmpty && lanReachable) return SyncRoute.lan;
  if (cloudUrl.trim().isNotEmpty) return SyncRoute.cloud;
  return SyncRoute.none;
}

/// A private-network `http://` address is a LAN (desktop) address, anything else is the cloud.
bool isLanUrl(String url) {
  final host = Uri.tryParse(url.trim())?.host ?? '';
  return host.isNotEmpty && isPrivateLanHost(host);
}

/// Opaque identity of the paired shop used to tag the outbox: two FNV-1a (32 bit) hashes of the token,
/// or of the host when there is no token. Never the token itself.
String shopIdentity({required String token, required String host}) {
  final src = token.trim().isNotEmpty
      ? 't:${token.trim()}'
      : 'h:${host.toLowerCase()}';
  String fnv(int seed) {
    var h = seed;
    for (final b in src.codeUnits) {
      h = ((h ^ b) * 0x01000193) & 0xFFFFFFFF;
    }
    return h.toRadixString(16).padLeft(8, '0');
  }

  return '${fnv(0x811c9dc5)}${fnv(0x9747b28c)}';
}

/// Prefix of a queue/session tag built from the server's own `shop_id` (stable across logins). Tags
/// without it are the legacy token hashes written by older app versions.
const String kRealShopPrefix = 's:';

/// Identity tag of a shop: the server `shop_id` when known (survives logout and password re-login),
/// else the legacy opaque hash of the token/host ([shopIdentity]).
String shopTag({
  required String shopId,
  required String token,
  required String host,
}) {
  final id = shopId.trim();
  return id.isNotEmpty
      ? '$kRealShopPrefix$id'
      : shopIdentity(token: token, host: host);
}

/// True for a tag built from a real server shop id.
bool isRealShopTag(String tag) => tag.startsWith(kRealShopPrefix);

/// True when a queue tagged [queueTag] must NOT be sent as [currentTag] (it belongs to another shop).
/// An empty tag is "unknown" and never blocks. A legacy (token hash) queue meeting a verified shop id is
/// adopted: it can only have been written by this phone, and blocking it would strand real work.
bool queueBelongsToOtherShop(String queueTag, String currentTag) {
  if (queueTag.isEmpty || currentTag.isEmpty || queueTag == currentTag) {
    return false;
  }
  if (!isRealShopTag(queueTag) && isRealShopTag(currentTag)) return false;
  return true;
}

/// Time between two automatic polls while the app is in the foreground. Pushes after a local change are
/// immediate; this only decides how often the phone asks the server for other devices' changes.
/// [unchangedPolls] = consecutive polls that found nothing new: the interval grows, then stays at 2 min.
Duration pollInterval(int unchangedPolls) {
  if (unchangedPolls < 3) return const Duration(seconds: 30);
  if (unchangedPolls < 10) return const Duration(seconds: 60);
  return const Duration(seconds: 120);
}

/// Exponential backoff with equal jitter: base * 2^(failures-1), capped, then half of it is random.
Duration backoffDelay(
  int failures, {
  Random? random,
  Duration base = const Duration(seconds: 4),
  Duration cap = const Duration(minutes: 5),
}) {
  if (failures <= 0) return Duration.zero;
  final exp = min(failures - 1, 20);
  final raw = base.inMilliseconds * (1 << exp);
  final capped = min(raw, cap.inMilliseconds);
  final half = capped ~/ 2;
  final jitter = ((random ?? Random()).nextDouble() * half).round();
  return Duration(milliseconds: half + jitter);
}

/// Drops from [queue] ONLY the events whose id the server acknowledged. Order is preserved.
List<PendingOutboxEvent> removeAcknowledged(
  List<PendingOutboxEvent> queue,
  Iterable<String> acceptedIds,
) {
  final ok = acceptedIds.toSet();
  return queue.where((e) => !ok.contains(e.id)).toList();
}

/// Short Uzbek status line for the connection indicator.
String connectionStatusText({
  required ConnectionKind kind,
  required int queued,
  String? repairRoute,
}) {
  switch (kind) {
    case ConnectionKind.cloud:
      return queued == 0
          ? 'Onlayn • server orqali'
          : "Onlayn • server • $queued ta amal yuborilmoqda";
    case ConnectionKind.lan:
      return queued == 0
          ? 'Onlayn • Wi-Fi orqali (kassa)'
          : "Onlayn • Wi-Fi • $queued ta amal yuborilmoqda";
    case ConnectionKind.offline:
      return queued == 0
          ? "Oflayn • internet ulansa avtomatik sinxronlanadi"
          : "Oflayn • $queued ta amal navbatda, internet ulansa yuboriladi";
    case ConnectionKind.needsPairing:
      return repairRoute == null
          ? "Qayta ulanish kerak • kassadagi QR-kodni skanerlang"
          : "Qayta ulanish kerak ($repairRoute) • kassadagi QR-kodni skanerlang";
  }
}

/// True for a shop sync token (`bz1....`) or any non-empty token: tokens are opaque to the app.
String cleanToken(String? raw) => (raw ?? '').trim();

/// Message shown to the user for a failure that needs attention.
String failureMessage(SyncFailureKind kind) {
  switch (kind) {
    case SyncFailureKind.reauth:
      return "Kirish kaliti mos kelmadi — kassadagi QR-kodni qayta skanerlang";
    case SyncFailureKind.license:
      return "Do'kon litsenziyasi yo'q yoki muddati tugagan — kassada litsenziyani tekshiring";
    case SyncFailureKind.conflict:
      return "Server o'zgarishni qabul qilmadi (ziddiyat) — ma'lumotlarni yangilab qayta urining";
    case SyncFailureKind.transient:
      return "Server bilan aloqa yo'q — amallar navbatda, keyinroq qayta uriniladi";
  }
}

/// Shown on the login screen after the server disconnected this device.
const String kSessionRevokedMessage = "Bu qurilma uzildi. Qayta kiring.";

/// True when a 401 body is `{"error":"session_revoked"}`.
bool isSessionRevokedBody(String? body) {
  if (body == null || body.isEmpty) return false;
  try {
    final j = jsonDecode(body);
    return j is Map && j['error'] == 'session_revoked';
  } on Object {
    return false;
  }
}
