import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import '../utils/pairing_parser.dart';

/// Default account server (same host the QR pairing uses).
const String kDefaultLoginBaseUrl = 'https://pos.baribiz.uz';

class LoginShop {
  const LoginShop({
    required this.shopId,
    required this.storeName,
    required this.syncUrl,
    required this.syncToken,
  });

  final String shopId;
  final String storeName;
  final String syncUrl;
  final String syncToken;

  /// Last 6 chars of the shop id, shown to tell same-named shops apart.
  String get shopIdTail =>
      shopId.length <= 6 ? shopId : shopId.substring(shopId.length - 6);

  /// Pairing URI for this shop: feeds the SAME guarded path the QR pairing uses.
  String get pairingUri => buildPairingUri(
    serverUrl: syncUrl,
    syncToken: syncToken,
    storeName: storeName,
    shopId: shopId,
  );
}

enum LoginFailure {
  invalidCredentials,
  tooManyAttempts,
  unsupported,
  network,
  badResponse,
  badServer,
}

class LoginResult {
  const LoginResult.ok({required this.phone, required this.shops})
    : failure = null,
      message = null,
      retryAfterSeconds = null;
  const LoginResult.fail(this.failure, this.message, {this.retryAfterSeconds})
    : phone = null,
      shops = const [];

  final String? phone;
  final List<LoginShop> shops;
  final LoginFailure? failure;
  final String? message;
  final int? retryAfterSeconds;

  bool get ok => failure == null;
}

/// `POST {baseUrl}/api/v1/auth/login` (no auth header). Never logs the password or tokens.
Future<LoginResult> loginWithPhonePassword({
  required http.Client client,
  required String baseUrl,
  required String phone,
  required String password,
  String? deviceId,
  String? deviceName,
  String kind = 'phone',
  Duration timeout = const Duration(seconds: 15),
}) async {
  final base = baseUrl.trim().replaceAll(RegExp(r'/+$'), '');
  final uri = Uri.tryParse(base);
  final host = uri?.host ?? '';
  final secure =
      uri != null &&
      ((uri.scheme == 'https' &&
              (isPublicCloudHost(host) || isPrivateLanHost(host))) ||
          (uri.scheme == 'http' && isPrivateLanHost(host)));
  if (!secure) {
    return const LoginResult.fail(
      LoginFailure.badServer,
      "Server manzili noto'g'ri. https://... ko'rinishida kiriting.",
    );
  }
  final http.Response res;
  try {
    res = await client
        .post(
          Uri.parse('$base/api/v1/auth/login'),
          headers: const {'Content-Type': 'application/json'},
          body: jsonEncode({
            'phone': phone,
            'password': password,
            if (deviceId != null && deviceId.isNotEmpty) 'device_id': deviceId,
            if (deviceName != null && deviceName.isNotEmpty)
              'device_name': deviceName,
            'kind': kind,
          }),
        )
        .timeout(timeout);
  } on Object {
    return const LoginResult.fail(
      LoginFailure.network,
      "Serverga ulanib bo'lmadi. Internetni tekshirib, qayta urining.",
    );
  }
  switch (res.statusCode) {
    case 200:
      return _parseOk(res.body);
    case 401:
      return const LoginResult.fail(
        LoginFailure.invalidCredentials,
        "Telefon raqami yoki parol noto'g'ri.",
      );
    case 429:
      final secs = int.tryParse(res.headers['retry-after']?.trim() ?? '');
      final wait = (secs != null && secs > 0) ? secs : null;
      return LoginResult.fail(
        LoginFailure.tooManyAttempts,
        wait == null
            ? "Juda ko'p urinish. Birozdan keyin qayta urining."
            : "Juda ko'p urinish. $wait soniyadan keyin qayta urining.",
        retryAfterSeconds: wait,
      );
    case 501:
      return const LoginResult.fail(
        LoginFailure.unsupported,
        "Bu serverda akkaunt bilan kirish yoqilmagan. POS QR-kodini skanerlang.",
      );
    default:
      return LoginResult.fail(
        LoginFailure.badResponse,
        'Server xatosi (${res.statusCode}). Keyinroq qayta urining.',
      );
  }
}

LoginResult _parseOk(String body) {
  const bad = LoginResult.fail(
    LoginFailure.badResponse,
    "Serverdan noto'g'ri javob keldi.",
  );
  try {
    final j = jsonDecode(body);
    if (j is! Map) return bad;
    final shops = <LoginShop>[];
    for (final s in (j['shops'] as List? ?? const [])) {
      if (s is! Map) continue;
      final url = (s['sync_url'] ?? '').toString().trim();
      final token = (s['sync_token'] ?? '').toString().trim();
      if (url.isEmpty || token.isEmpty) continue;
      shops.add(
        LoginShop(
          shopId: (s['shop_id'] ?? '').toString(),
          storeName: (s['store_name'] ?? '').toString().trim(),
          syncUrl: url,
          syncToken: token,
        ),
      );
    }
    if (shops.isEmpty) {
      return const LoginResult.fail(
        LoginFailure.badResponse,
        "Bu akkauntga do'kon biriktirilmagan.",
      );
    }
    return LoginResult.ok(phone: (j['phone'] ?? '').toString(), shops: shops);
  } on Object {
    return bad;
  }
}
