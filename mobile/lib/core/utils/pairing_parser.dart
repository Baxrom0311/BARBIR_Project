import 'dart:convert';

/// Parsed server connection config extracted from a Bari Biz! pairing QR code.
class PairingConfig {
  const PairingConfig({
    required this.serverUrl,
    this.syncToken,
    this.storeName,
    this.lanUrl,
    this.shopId,
  });

  final String serverUrl;

  /// Optional server shop id (`shop=` / `shop_id`): lets the phone keep the shop identity of its queued
  /// events across logins. Absent in the old QR format.
  final String? shopId;

  /// Optional desktop address on the local Wi-Fi (`lan=` / `lan_url`), only accepted for private hosts.
  final String? lanUrl;
  final String? syncToken;
  final String? storeName;
}

/// Builds a compact pairing URI suitable for rendering in a QR code on Desktop / Server.
String buildPairingUri({
  required String serverUrl,
  required String syncToken,
  String? storeName,
  String? shopId,
}) {
  final cleanUrl = serverUrl.trim().replaceAll(RegExp(r'/+$'), '');
  final params = <String, String>{
    'url': cleanUrl,
    if (syncToken.trim().isNotEmpty) 'token': syncToken.trim(),
    if (storeName != null && storeName.trim().isNotEmpty)
      'store': storeName.trim(),
    if (shopId != null && shopId.trim().isNotEmpty) 'shop': shopId.trim(),
  };
  return Uri(scheme: 'baribiz', host: 'pair', queryParameters: params)
      .toString();
}

/// Parses a scanned pairing QR string. Supports:
/// 1. `baribiz://pair?url=http://192.168.1.10:8080&token=...&store=...`
/// 2. JSON `{"url":"http://...","token":"...","store":"..."}`
/// 3. Direct `http://...` or `https://...` URLs (optional `?token=...`)
PairingConfig? parsePairingCode(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty) return null;

  // 1. Custom URI scheme: baribiz://pair?...
  if (trimmed.toLowerCase().startsWith('baribiz://')) {
    final uri = Uri.tryParse(trimmed);
    if (uri == null) return null;
    // link/login codes are handled by parseQrAction, never as a token pairing.
    final h = uri.host.toLowerCase();
    if (h == 'link' || h == 'login') return null;
    final url = uri.queryParameters['url']?.trim();
    if (url == null || url.isEmpty || !_isHttpUrl(url)) return null;
    final token = uri.queryParameters['token']?.trim();
    final store = uri.queryParameters['store']?.trim();
    return PairingConfig(
      serverUrl: url.replaceAll(RegExp(r'/+$'), ''),
      syncToken: (token != null && token.isNotEmpty) ? token : null,
      storeName: (store != null && store.isNotEmpty) ? store : null,
      lanUrl: _cleanLan(uri.queryParameters['lan']),
      shopId: _cleanShopId(uri.queryParameters['shop']),
    );
  }

  // 2. JSON object payload
  if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
    try {
      final decoded = jsonDecode(trimmed);
      if (decoded is Map<String, dynamic>) {
        final url = (decoded['url'] ?? decoded['server_url'] ?? '')
            .toString()
            .trim();
        if (!_isHttpUrl(url)) return null;
        final token = (decoded['token'] ?? decoded['sync_token'] ?? '')
            .toString()
            .trim();
        final store =
            (decoded['store'] ?? decoded['store_name'] ?? '').toString().trim();
        return PairingConfig(
          serverUrl: url.replaceAll(RegExp(r'/+$'), ''),
          syncToken: token.isNotEmpty ? token : null,
          storeName: store.isNotEmpty ? store : null,
          lanUrl: _cleanLan(decoded['lan'] ?? decoded['lan_url']),
          shopId: _cleanShopId(decoded['shop'] ?? decoded['shop_id']),
        );
      }
    } catch (_) {
      return null;
    }
  }

  // 3. Plain HTTP/HTTPS URL
  if (_isHttpUrl(trimmed)) {
    final uri = Uri.tryParse(trimmed);
    if (uri == null || uri.host.isEmpty) return null;
    final token = uri.queryParameters['token']?.trim();
    final store = uri.queryParameters['store']?.trim();
    final cleanUri = Uri(
      scheme: uri.scheme,
      host: uri.host,
      port: uri.hasPort ? uri.port : null,
      path: uri.path == '/pair' ? '' : uri.path,
    );
    return PairingConfig(
      serverUrl: cleanUri.toString().replaceAll(RegExp(r'/+$'), ''),
      syncToken: (token != null && token.isNotEmpty) ? token : null,
      storeName: (store != null && store.isNotEmpty) ? store : null,
    );
  }

  return null;
}

String? _cleanShopId(Object? raw) {
  final v = (raw ?? '').toString().trim();
  if (v.isEmpty || v.length > 128) return null;
  return v;
}

String? _cleanLan(Object? raw) {
  final v = (raw ?? '').toString().trim().replaceAll(RegExp(r'/+$'), '');
  if (v.isEmpty || !_isHttpUrl(v)) return null;
  final host = Uri.tryParse(v)?.host ?? '';
  return isPrivateLanHost(host) ? v : null;
}

bool _isHttpUrl(String value) {
  final lower = value.toLowerCase();
  if (!(lower.startsWith('http://') || lower.startsWith('https://'))) {
    return false;
  }
  final host = Uri.tryParse(value)?.host ?? '';
  if (host.isEmpty) return false;
  // SECURITY: the sync token travels in every request, so cleartext http:// is only accepted for
  // private IPv4 addresses (the POS Wi-Fi server). Internet hosts must use https://.
  if (lower.startsWith('http://')) return isPrivateLanHost(host);
  // https:// to a private IP is a LAN address; anything else must be a real internet host.
  return isPrivateLanHost(host) || isPublicCloudHost(host);
}

/// True only for RFC1918 private IPv4 literals (10/8, 172.16/12, 192.168/16). `localhost`, loopback
/// and `*.local` (mDNS, spoofable on any Wi-Fi) are NOT trusted as the POS address.
bool isPrivateLanHost(String host) {
  final o = _ipv4(host);
  if (o == null) return false;
  final a = o[0];
  final b = o[1];
  return a == 10 ||
      (a == 172 && b >= 16 && b <= 31) ||
      (a == 192 && b == 168);
}

/// A host acceptable for the cloud slot: not empty, not `localhost`/`*.local`/`*.localhost`/`*.internal`,
/// and not a loopback, unspecified, link-local or private IPv4 literal.
bool isPublicCloudHost(String host) {
  final h = host.toLowerCase().trim();
  if (h.isEmpty || h == 'localhost' || h.contains(':')) return false;
  if (h.endsWith('.local') ||
      h.endsWith('.localhost') ||
      h.endsWith('.internal') ||
      h.endsWith('.lan')) {
    return false;
  }
  final o = _ipv4(h);
  if (o != null) {
    final a = o[0];
    final b = o[1];
    if (a == 0 || a == 127 || a >= 224) return false;
    if (a == 169 && b == 254) return false;
    return !isPrivateLanHost(h);
  }
  return h.contains('.');
}

List<int>? _ipv4(String host) {
  final parts = host.toLowerCase().split('.');
  if (parts.length != 4) return null;
  final o = <int>[];
  for (final p in parts) {
    if (!RegExp(r'^\d{1,3}$').hasMatch(p)) return null;
    final v = int.parse(p);
    if (v > 255) return null;
    o.add(v);
  }
  return o;
}

/// What a scanned `baribiz://link` or `baribiz://login` QR asks for.
enum QrActionKind {
  /// `baribiz://link?c=<CODE>&u=<url>`: shown by a logged-in POS, the phone claims it.
  link,

  /// `baribiz://login?c=<CODE>`: shown by a not-logged-in device, the logged-in phone approves it.
  login,
}

class QrAction {
  const QrAction({required this.kind, required this.code, this.serverUrl});

  final QrActionKind kind;

  /// Upper-case code, e.g. `ABCD-2345`.
  final String code;

  /// Base URL from `u=` (link only). Same host rules as the pairing QR.
  final String? serverUrl;
}

final RegExp _codeRe = RegExp(r'^[A-Z0-9-]{4,32}$');

/// Parses the rotating `baribiz://link?c=..&u=..` and `baribiz://login?c=..` codes. Returns null for
/// anything else (including the old `baribiz://pair` format: use [parsePairingCode] for that).
QrAction? parseQrAction(String raw) {
  final trimmed = raw.trim();
  if (!trimmed.toLowerCase().startsWith('baribiz://')) return null;
  final uri = Uri.tryParse(trimmed);
  if (uri == null) return null;
  final host = uri.host.toLowerCase();
  if (host != 'link' && host != 'login') return null;
  final code = (uri.queryParameters['c'] ?? '').trim().toUpperCase();
  if (!_codeRe.hasMatch(code)) return null;
  if (host == 'login') {
    return QrAction(kind: QrActionKind.login, code: code);
  }
  final u = (uri.queryParameters['u'] ?? '').trim();
  if (u.isEmpty || !_isHttpUrl(u)) return null;
  return QrAction(
    kind: QrActionKind.link,
    code: code,
    serverUrl: u.replaceAll(RegExp(r'/+$'), ''),
  );
}
