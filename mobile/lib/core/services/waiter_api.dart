import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:http/http.dart' as http;

import '../../models/cafe_waiter.dart';
import '../../models/guest_call.dart';

/// Waiter app client for the kassa's Wi-Fi server (`desktop/src/sync/local_http/`), with the phone's
/// existing pairing token. Contract: docs/superpowers/specs/2026-12-26-cafe-phase3-waiter-analytics.md.
enum WaiterError {
  /// The phone has no kassa Wi-Fi address (cloud-only pairing).
  notPaired,

  /// 401/403: the kassa does not accept the token.
  unauthorized,

  /// The kassa program does not have the waiter API yet (404/405/501 on menu/tables).
  notAvailable,

  /// 404 on an order / table.
  notFound,

  /// 409 `table_busy_other_waiter`.
  tableBusy,

  /// 422 / 400 with the kassa's message.
  validation,
  timeout,
  network,
  server,
  badResponse,
}

String waiterErrorMessage(WaiterError e) {
  switch (e) {
    case WaiterError.notPaired:
      return "Ofitsiant rejimi uchun telefon kassaga Wi-Fi orqali ulanishi kerak. "
          "POS Ulash bo'limida kassadagi QR-kodni skanerlang yoki \"Wi-Fi'dan POS topish\"ni bosing";
    case WaiterError.unauthorized:
      return "Kassa bu telefonni tanimadi. POS Ulash bo'limida qayta ulang";
    case WaiterError.notAvailable:
      return "Kassa dasturida ofitsiant rejimi hali yo'q. Kassa dasturini yangilang";
    case WaiterError.notFound:
      return 'Stol yoki buyurtma topilmadi. Ro\'yxatni yangilang';
    case WaiterError.tableBusy:
      return 'Bu stolga boshqa ofitsiant xizmat qilmoqda';
    case WaiterError.validation:
      return "Kassa buyurtmani qabul qilmadi";
    case WaiterError.timeout:
      return "Kassa javob bermadi. Telefon va kassa bitta Wi-Fi'da ekanini tekshiring";
    case WaiterError.network:
      return "Kassaga ulanib bo'lmadi. Wi-Fi va kassa yoqilganini tekshiring";
    case WaiterError.server:
      return 'Kassada xatolik. Birozdan keyin qayta urinib ko\'ring';
    case WaiterError.badResponse:
      return "Kassa noto'g'ri javob berdi";
  }
}

class WaiterResult<T> {
  const WaiterResult.ok(this.value) : error = null, detail = '';
  const WaiterResult.fail(this.error, {this.detail = ''}) : value = null;

  final T? value;
  final WaiterError? error;

  /// The kassa's own message (422 `message`), shown as is when present.
  final String detail;

  bool get ok => error == null;
  String get message => detail.isNotEmpty ? detail : waiterErrorMessage(error!);

  /// The kassa definitely did not apply the request (it answered with a refusal). Network trouble,
  /// timeouts, 5xx, 401 and unreadable answers are NOT definite: the order may have been added.
  bool get definitelyRejected =>
      error == WaiterError.validation ||
      error == WaiterError.tableBusy ||
      error == WaiterError.notFound;
}

class WaiterApi {
  WaiterApi({
    required this.baseUrl,
    required this.client,
    required this.deviceId,
    this.token = '',
    this.licenseToken = '',
    this.appVersion = '',
  });

  final String baseUrl;
  final http.Client client;
  final String deviceId;
  final String token;
  final String licenseToken;
  final String appVersion;

  static const Duration _getTimeout = Duration(seconds: 6);
  static const Duration _postTimeout = Duration(seconds: 12);

  String get _base => baseUrl.trim().replaceAll(RegExp(r'/+$'), '');

  Map<String, String> get _headers => {
    'Content-Type': 'application/json; charset=utf-8',
    'Accept': 'application/json',
    'X-Device-ID': deviceId,
    if (token.trim().isNotEmpty) 'Authorization': 'Bearer ${token.trim()}',
    if (licenseToken.isNotEmpty) 'X-License-Token': licenseToken,
    if (appVersion.isNotEmpty) 'X-App-Version': appVersion,
  };

  Future<WaiterResult<CafeMenu>> fetchMenu() => _get(
    '/api/v1/cafe/menu',
    (d) => d is Map ? CafeMenu.fromJson(Map<String, dynamic>.from(d)) : null,
    missingMeansNotAvailable: true,
  );

  Future<WaiterResult<List<CafeTable>>> fetchTables() => _get(
    '/api/v1/cafe/tables',
    (d) => d is Map || d is List ? CafeTable.listFromJson(d) : null,
    missingMeansNotAvailable: true,
  );

  Future<WaiterResult<OpenOrder>> fetchOrder(String id) => _get(
    '/api/v1/cafe/orders/${Uri.encodeComponent(id)}',
    _order,
  );

  /// Sends [body] (see [buildOrderRequest]) exactly as given.
  Future<WaiterResult<OpenOrder>> sendOrder(Map<String, dynamic> body) =>
      _run(
        () => client
            .post(
              Uri.parse('$_base/api/v1/cafe/orders'),
              headers: _headers,
              body: jsonEncode(body),
            )
            .timeout(_postTimeout),
        _order,
      );

  /// Guest calls from table QR cards (module `qr_call`). An older kassa answers 404: the caller shows nothing.
  Future<WaiterResult<GuestCallList>> fetchCalls() => _get(
    '/api/v1/cafe/calls',
    GuestCallList.fromJson,
  );

  /// "OK" on a guest call: hidden on the kassa and every phone, acknowledged to the cloud.
  Future<WaiterResult<bool>> dismissCall(String id) => _run(
    () => client
        .post(
          Uri.parse('$_base/api/v1/cafe/calls/${Uri.encodeComponent(id)}/dismiss'),
          headers: _headers,
        )
        .timeout(_getTimeout),
    (d) => d is Map && d['ok'] == true ? true : null,
  );

  static OpenOrder? _order(Object? d) {
    if (d is! Map) return null;
    final o = OpenOrder.fromJson(Map<String, dynamic>.from(d));
    return o.id.isEmpty ? null : o;
  }

  Future<WaiterResult<T>> _get<T>(
    String path,
    T? Function(Object? decoded) parse, {
    bool missingMeansNotAvailable = false,
  }) => _run(
    () => client.get(Uri.parse('$_base$path'), headers: _headers).timeout(_getTimeout),
    parse,
    missingMeansNotAvailable: missingMeansNotAvailable,
  );

  Future<WaiterResult<T>> _run<T>(
    Future<http.Response> Function() call,
    T? Function(Object? decoded) parse, {
    bool missingMeansNotAvailable = false,
  }) async {
    if (_base.isEmpty) return const WaiterResult.fail(WaiterError.notPaired);
    final http.Response resp;
    try {
      resp = await call();
    } on TimeoutException {
      return const WaiterResult.fail(WaiterError.timeout);
    } on SocketException {
      return const WaiterResult.fail(WaiterError.network);
    } on http.ClientException {
      return const WaiterResult.fail(WaiterError.network);
    } on FormatException {
      return const WaiterResult.fail(WaiterError.notPaired);
    } on Object {
      return const WaiterResult.fail(WaiterError.network);
    }
    final status = resp.statusCode;
    if (status >= 200 && status < 300) {
      try {
        final v = parse(jsonDecode(utf8.decode(resp.bodyBytes)));
        if (v == null) return const WaiterResult.fail(WaiterError.badResponse);
        return WaiterResult.ok(v);
      } on Object {
        return const WaiterResult.fail(WaiterError.badResponse);
      }
    }
    final detail = _errorMessage(resp);
    switch (status) {
      case 401:
      case 403:
        return const WaiterResult.fail(WaiterError.unauthorized);
      case 404:
        return WaiterResult.fail(
          missingMeansNotAvailable ? WaiterError.notAvailable : WaiterError.notFound,
        );
      case 405:
      case 501:
        return const WaiterResult.fail(WaiterError.notAvailable);
      case 409:
        return WaiterResult.fail(WaiterError.tableBusy, detail: detail);
      case 400:
      case 422:
        return WaiterResult.fail(WaiterError.validation, detail: detail);
      default:
        return const WaiterResult.fail(WaiterError.server);
    }
  }

  /// `{"error":"validation","message":"..."}` -> the message ('' when there is none).
  static String _errorMessage(http.Response resp) {
    try {
      final d = jsonDecode(utf8.decode(resp.bodyBytes));
      if (d is Map) {
        final m = d['message'];
        if (m is String && m.trim().isNotEmpty) return m.trim();
      }
    } on Object {
      // not JSON
    }
    return '';
  }
}
