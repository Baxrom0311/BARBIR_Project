import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:http/http.dart' as http;

import '../../models/price_lists.dart';
import 'sync_logic.dart';

/// Wholesale price lists (`GET /api/v1/price-lists`, `GET /api/v1/price-lists/{id}/prices`). Read-only. Old servers
/// and the kassa's Wi-Fi server answer 404 / 501: the screen says the lists are only on the cloud.
class PriceListsFetch<T> {
  const PriceListsFetch.ok(T this.data) : unsupported = false, error = null, sessionRevoked = false;
  const PriceListsFetch.unsupported() : data = null, unsupported = true, error = null, sessionRevoked = false;
  const PriceListsFetch.fail(String this.error, {this.sessionRevoked = false}) : data = null, unsupported = false;

  final T? data;
  final bool unsupported;
  final String? error;
  final bool sessionRevoked;
}

Future<PriceListsFetch<T>> _get<T>({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String path,
  required T Function(Map<String, dynamic>) parse,
  Duration timeout = const Duration(seconds: 15),
}) async {
  try {
    final base = baseUrl.trim().replaceAll(RegExp(r'/+$'), '');
    final resp = await client
        .get(Uri.parse('$base$path'), headers: {
          'Accept': 'application/json',
          'X-Device-ID': deviceId,
          if (token.trim().isNotEmpty) 'Authorization': 'Bearer ${token.trim()}',
        })
        .timeout(timeout);
    switch (resp.statusCode) {
      case 200:
        break;
      case 404:
      case 501:
        return PriceListsFetch<T>.unsupported();
      case 401:
        return isSessionRevokedBody(resp.body)
            ? PriceListsFetch<T>.fail(kSessionRevokedMessage, sessionRevoked: true)
            : PriceListsFetch<T>.fail("Ruxsat yo'q. Qurilmani qayta ulang");
      default:
        return PriceListsFetch<T>.fail("Narx ro'yxatlari yuklanmadi (HTTP ${resp.statusCode})");
    }
    final body = jsonDecode(utf8.decode(resp.bodyBytes));
    if (body is! Map) return PriceListsFetch<T>.fail("Server noto'g'ri javob berdi");
    return PriceListsFetch<T>.ok(parse(body.cast<String, dynamic>()));
  } on TimeoutException {
    return PriceListsFetch<T>.fail("Javob kechikdi. Qayta urinib ko'ring");
  } on SocketException {
    return PriceListsFetch<T>.fail("Internet yo'q yoki server bilan aloqa uzildi");
  } on http.ClientException {
    return PriceListsFetch<T>.fail("Internet yo'q yoki server bilan aloqa uzildi");
  } on FormatException {
    return PriceListsFetch<T>.fail("Server noto'g'ri javob berdi");
  }
}

Future<PriceListsFetch<PriceLists>> fetchPriceListsRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
}) => _get(
  client: client,
  baseUrl: baseUrl,
  token: token,
  deviceId: deviceId,
  path: '/api/v1/price-lists',
  parse: PriceLists.fromJson,
);

Future<PriceListsFetch<List<ProductPrice>>> fetchProductPricesRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String listId,
}) => _get(
  client: client,
  baseUrl: baseUrl,
  token: token,
  deviceId: deviceId,
  path: '/api/v1/price-lists/${Uri.encodeComponent(listId)}/prices',
  parse: ProductPrice.listFromJson,
);
