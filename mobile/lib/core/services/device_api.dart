import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import '../utils/pairing_parser.dart';
import 'login_api.dart';

enum DeviceApiError {
  /// 404: code invalid, used or expired.
  invalidOrExpired,
  tooManyRequests,

  /// 400 match_failed
  matchFailed,

  /// 403 shop_unavailable
  shopUnavailable,

  /// 401 session_revoked: this device was disconnected.
  sessionRevoked,

  /// Any other 401/403: token not accepted.
  unauthorized,
  network,
  badServer,
  badResponse,
}

/// Common result: [error] is null on success.
class DeviceApiResult<T> {
  const DeviceApiResult.ok(this.value) : error = null, status = 200;
  const DeviceApiResult.fail(this.error, {this.status = 0}) : value = null;

  final T? value;
  final DeviceApiError? error;
  final int status;

  bool get ok => error == null;
}

/// Pending QR login request, as shown to the approving phone.
class QrRequestInfo {
  const QrRequestInfo({
    required this.deviceName,
    required this.deviceKind,
    required this.deviceIdTail,
    required this.ip,
    required this.requestedSecondsAgo,
    required this.expiresIn,
  });

  final String deviceName;
  final String deviceKind;
  final String deviceIdTail;
  final String ip;
  final int requestedSecondsAgo;
  final int expiresIn;

  static QrRequestInfo? fromJson(Object? j) {
    if (j is! Map) return null;
    int n(Object? v) => v is num ? v.toInt() : int.tryParse('$v') ?? 0;
    return QrRequestInfo(
      deviceName: (j['device_name'] ?? '').toString(),
      deviceKind: (j['device_kind'] ?? '').toString(),
      deviceIdTail: (j['device_id_tail'] ?? '').toString(),
      ip: (j['ip'] ?? '').toString(),
      requestedSecondsAgo: n(j['requested_seconds_ago']),
      expiresIn: n(j['expires_in']),
    );
  }
}

class DeviceSession {
  const DeviceSession({
    required this.id,
    required this.deviceName,
    required this.kind,
    required this.createdAt,
    required this.lastSeen,
    required this.ipMasked,
    required this.via,
    required this.current,
    this.legacy = false,
  });

  /// A kassa that talks with the old shop token (no session row): listed from `/devices`, cannot be revoked.
  final bool legacy;
  final String id;
  final String deviceName;
  final String kind;
  final DateTime? createdAt;
  final DateTime? lastSeen;
  final String ipMasked;
  final String via;
  final bool current;

  static DeviceSession? fromJson(Object? j) {
    if (j is! Map) return null;
    final id = (j['id'] ?? '').toString();
    if (id.isEmpty) return null;
    return DeviceSession(
      id: id,
      deviceName: (j['device_name'] ?? '').toString(),
      kind: (j['kind'] ?? '').toString(),
      createdAt: DateTime.tryParse((j['created_at'] ?? '').toString()),
      lastSeen: DateTime.tryParse((j['last_seen'] ?? '').toString()),
      ipMasked: (j['ip_masked'] ?? '').toString(),
      via: (j['via'] ?? '').toString(),
      current: j['current'] == true,
    );
  }
}

/// Parses `{"sessions":[...]}`; null when the shape is wrong.
List<DeviceSession>? parseSessions(String body) {
  try {
    final j = jsonDecode(body);
    if (j is! Map || j['sessions'] is! List) return null;
    return [
      for (final s in (j['sessions'] as List)) ?DeviceSession.fromJson(s),
    ];
  } on Object {
    return null;
  }
}

/// Parses `{"devices":[{device_id,kassa_no,...}]}` (kassas using the old shop token) into read-only rows.
List<DeviceSession>? parseLegacyDevices(String body) {
  try {
    final j = jsonDecode(body);
    if (j is! Map || j['devices'] is! List) return null;
    final out = <DeviceSession>[];
    for (final d in (j['devices'] as List)) {
      if (d is! Map) continue;
      final id = (d['device_id'] ?? '').toString();
      if (id.isEmpty) continue;
      final no = d['kassa_no'];
      out.add(
        DeviceSession(
          id: 'legacy:$id',
          deviceName: 'Kassa ${no is num ? no.toInt() : 1}',
          kind: 'pos',
          createdAt: DateTime.tryParse((d['first_seen'] ?? '').toString()),
          lastSeen: DateTime.tryParse((d['last_seen'] ?? '').toString()),
          ipMasked: '',
          via: 'legacy',
          current: false,
          legacy: true,
        ),
      );
    }
    return out;
  } on Object {
    return null;
  }
}

/// "hozir", "5 daqiqa oldin", "3 soat oldin", "2 kun oldin".
String formatLastSeen(DateTime? t, {DateTime? now}) {
  if (t == null) return "noma'lum";
  final d = (now ?? DateTime.now()).toUtc().difference(t.toUtc());
  if (d.inSeconds < 90) return 'hozir';
  if (d.inMinutes < 60) return '${d.inMinutes} daqiqa oldin';
  if (d.inHours < 24) return '${d.inHours} soat oldin';
  return '${d.inDays} kun oldin';
}

String viaLabel(String via) {
  switch (via) {
    case 'login':
      return 'Parol bilan';
    case 'signup':
      return "Ro'yxatdan o'tish";
    case 'claim':
      return 'Kod bilan';
    case 'qr':
      return 'QR bilan';
    case 'legacy':
      return 'Eski kalit';
    default:
      return via.isEmpty ? '-' : via;
  }
}

String? _secureBase(String baseUrl) {
  final base = baseUrl.trim().replaceAll(RegExp(r'/+$'), '');
  final uri = Uri.tryParse(base);
  final host = uri?.host ?? '';
  final ok =
      uri != null &&
      ((uri.scheme == 'https' &&
              (isPublicCloudHost(host) || isPrivateLanHost(host))) ||
          (uri.scheme == 'http' && isPrivateLanHost(host)));
  return ok ? base : null;
}

String _errorCode(String body) {
  try {
    final j = jsonDecode(body);
    if (j is Map) return (j['error'] ?? '').toString();
  } on Object {
    // not JSON
  }
  return '';
}

DeviceApiError _mapError(http.Response res) {
  final code = _errorCode(res.body);
  switch (res.statusCode) {
    case 401:
      return code == 'session_revoked'
          ? DeviceApiError.sessionRevoked
          : DeviceApiError.unauthorized;
    case 403:
      return code == 'shop_unavailable'
          ? DeviceApiError.shopUnavailable
          : DeviceApiError.unauthorized;
    case 400:
      return code == 'match_failed'
          ? DeviceApiError.matchFailed
          : DeviceApiError.badResponse;
    case 404:
      return DeviceApiError.invalidOrExpired;
    case 429:
      return DeviceApiError.tooManyRequests;
    default:
      return DeviceApiError.badServer;
  }
}

Map<String, String> _headers(String? token) => {
  'Content-Type': 'application/json',
  if (token != null && token.trim().isNotEmpty)
    'Authorization': 'Bearer ${token.trim()}',
};

Future<DeviceApiResult<T>> _call<T>({
  required http.Client client,
  required String baseUrl,
  required String method,
  required String path,
  String? token,
  Object? body,
  required T? Function(http.Response) parse,
  Duration timeout = const Duration(seconds: 15),
}) async {
  final base = _secureBase(baseUrl);
  if (base == null) {
    return const DeviceApiResult.fail(DeviceApiError.badServer);
  }
  final uri = Uri.parse('$base$path');
  final http.Response res;
  try {
    final h = _headers(token);
    switch (method) {
      case 'GET':
        res = await client.get(uri, headers: h).timeout(timeout);
      case 'DELETE':
        res = await client.delete(uri, headers: h).timeout(timeout);
      default:
        res = await client
            .post(uri, headers: h, body: jsonEncode(body ?? const {}))
            .timeout(timeout);
    }
  } on Object {
    return const DeviceApiResult.fail(DeviceApiError.network);
  }
  if (res.statusCode != 200) {
    return DeviceApiResult.fail(_mapError(res), status: res.statusCode);
  }
  final v = parse(res);
  if (v == null) return const DeviceApiResult.fail(DeviceApiError.badResponse);
  return DeviceApiResult.ok(v);
}

/// `POST /auth/link/claim` (no auth): exchanges the POS link code for this phone's own shop session.
Future<DeviceApiResult<LoginShop>> claimLinkCode({
  required http.Client client,
  required String baseUrl,
  required String code,
  required String deviceId,
  required String deviceName,
  String kind = 'phone',
}) => _call<LoginShop>(
  client: client,
  baseUrl: baseUrl,
  method: 'POST',
  path: '/api/v1/auth/link/claim',
  body: {
    'code': code,
    'device_id': deviceId,
    'device_name': deviceName,
    'kind': kind,
  },
  parse: (res) {
    try {
      final j = jsonDecode(res.body);
      if (j is! Map) return null;
      final url = (j['sync_url'] ?? '').toString().trim();
      final tok = (j['sync_token'] ?? '').toString().trim();
      if (url.isEmpty || tok.isEmpty) return null;
      return LoginShop(
        shopId: (j['shop_id'] ?? '').toString(),
        storeName: (j['store_name'] ?? '').toString().trim(),
        syncUrl: url,
        syncToken: tok,
      );
    } on Object {
      return null;
    }
  },
);

/// `GET /auth/qr/info?code=X` (shop Bearer).
Future<DeviceApiResult<QrRequestInfo>> fetchQrInfo({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String code,
}) => _call<QrRequestInfo>(
  client: client,
  baseUrl: baseUrl,
  method: 'GET',
  path: '/api/v1/auth/qr/info?code=${Uri.encodeQueryComponent(code)}',
  token: token,
  parse: (res) {
    try {
      return QrRequestInfo.fromJson(jsonDecode(res.body));
    } on Object {
      return null;
    }
  },
);

/// `POST /auth/qr/approve`. The value is the store name (empty on deny).
Future<DeviceApiResult<String>> answerQrRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String code,
  required bool approve,
  String? match,
}) => _call<String>(
  client: client,
  baseUrl: baseUrl,
  method: 'POST',
  path: '/api/v1/auth/qr/approve',
  token: token,
  body: {'code': code, 'approve': approve, if (approve) 'match': match ?? ''},
  parse: (res) {
    try {
      final j = jsonDecode(res.body);
      if (j is! Map || j['ok'] != true) return null;
      return (j['store_name'] ?? '').toString();
    } on Object {
      return null;
    }
  },
);

Future<DeviceApiResult<List<DeviceSession>>> fetchSessions({
  required http.Client client,
  required String baseUrl,
  required String token,
}) async {
  final res = await _call<List<DeviceSession>>(
    client: client,
    baseUrl: baseUrl,
    method: 'GET',
    path: '/api/v1/sessions',
    token: token,
    parse: (res) => parseSessions(res.body),
  );
  final sessions = res.value;
  if (sessions == null) return res;
  // Kassas on the old shop token have no session: add them from /devices (best effort, never fails the list).
  final legacy = await _call<List<DeviceSession>>(
    client: client,
    baseUrl: baseUrl,
    method: 'GET',
    path: '/api/v1/devices',
    token: token,
    parse: (res) => parseLegacyDevices(res.body),
  );
  final extra = legacy.value ?? const <DeviceSession>[];
  final merged = [...sessions, ...extra]
    ..sort((a, b) {
      if (a.current != b.current) return a.current ? -1 : 1;
      final at = a.lastSeen?.millisecondsSinceEpoch ?? 0;
      final bt = b.lastSeen?.millisecondsSinceEpoch ?? 0;
      return bt.compareTo(at);
    });
  return DeviceApiResult.ok(merged);
}

Future<DeviceApiResult<bool>> revokeSessionById({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String id,
}) => _call<bool>(
  client: client,
  baseUrl: baseUrl,
  method: 'DELETE',
  path: '/api/v1/sessions/${Uri.encodeComponent(id)}',
  token: token,
  parse: (_) => true,
);

Future<DeviceApiResult<bool>> revokeOtherSessions({
  required http.Client client,
  required String baseUrl,
  required String token,
}) => _call<bool>(
  client: client,
  baseUrl: baseUrl,
  method: 'POST',
  path: '/api/v1/sessions/revoke-others',
  token: token,
  parse: (_) => true,
);

Future<DeviceApiResult<bool>> logoutRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
}) => _call<bool>(
  client: client,
  baseUrl: baseUrl,
  method: 'POST',
  path: '/api/v1/auth/logout',
  token: token,
  parse: (_) => true,
  timeout: const Duration(seconds: 8),
);
