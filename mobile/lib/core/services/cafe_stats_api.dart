import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:http/http.dart' as http;

import 'sync_logic.dart';

/// Cafe analytics (`GET /api/v1/cafe/stats?from&to`, phase 3). Read-only. Parsed tolerantly: a missing field is 0,
/// a short `hourly` list is padded to 24. Old servers answer 404 (or 501): the card simply stays hidden.

int _i(Object? v) => v is num ? v.round() : 0;
double _d(Object? v) => v is num ? v.toDouble() : 0;
String _s(Object? v) => v is String ? v : '';

class CafeTopDish {
  const CafeTopDish({
    required this.productId,
    required this.name,
    required this.qty,
    required this.revenueUzs,
    required this.profitUzs,
  });

  final String productId;
  final String name;
  final int qty;
  final int revenueUzs;
  final int profitUzs;

  factory CafeTopDish.fromJson(Map<String, dynamic> j) => CafeTopDish(
    productId: _s(j['product_id']),
    name: _s(j['name']),
    qty: _i(j['qty']),
    revenueUzs: _i(j['revenue_uzs']),
    profitUzs: _i(j['profit_uzs']),
  );
}

class CafeStats {
  const CafeStats({
    this.from = '',
    this.to = '',
    this.orders = 0,
    this.revenueUzs = 0,
    this.avgCheckUzs = 0,
    this.serviceChargeUzs = 0,
    this.profitUzs = 0,
    this.dineIn = 0,
    this.takeaway = 0,
    this.delivery = 0,
    this.itemsQty = 0,
    this.avgItemsPerOrder = 0,
    this.kitchenFailed = 0,
    this.hourly = const [],
    this.topDishes = const [],
  });

  final String from;
  final String to;
  final int orders;
  final int revenueUzs;
  final int avgCheckUzs;
  final int serviceChargeUzs;
  final int profitUzs;
  final int dineIn;
  final int takeaway;
  final int delivery;
  final int itemsQty;
  final double avgItemsPerOrder;
  final int kitchenFailed;

  /// Always 24 entries (orders per Tashkent hour).
  final List<int> hourly;
  final List<CafeTopDish> topDishes;

  /// The busiest hour (0..23), or null without orders.
  int? get peakHour {
    var best = -1;
    var bestN = 0;
    for (var h = 0; h < hourly.length; h++) {
      if (hourly[h] > bestN) {
        bestN = hourly[h];
        best = h;
      }
    }
    return best < 0 ? null : best;
  }

  /// Share (0..1) of an order type count.
  double share(int n) => orders <= 0 ? 0 : (n / orders).clamp(0, 1).toDouble();

  factory CafeStats.fromJson(Map<String, dynamic> j) {
    final rawHours = j['hourly'];
    final hours = List<int>.filled(24, 0);
    if (rawHours is List) {
      for (var h = 0; h < rawHours.length && h < 24; h++) {
        hours[h] = _i(rawHours[h]);
      }
    }
    final rawTop = j['top_dishes'];
    return CafeStats(
      from: _s(j['from']),
      to: _s(j['to']),
      orders: _i(j['orders']),
      revenueUzs: _i(j['revenue_uzs']),
      avgCheckUzs: _i(j['avg_check_uzs']),
      serviceChargeUzs: _i(j['service_charge_uzs']),
      profitUzs: _i(j['profit_uzs']),
      dineIn: _i(j['dine_in']),
      takeaway: _i(j['takeaway']),
      delivery: _i(j['delivery']),
      itemsQty: _i(j['items_qty']),
      avgItemsPerOrder: _d(j['avg_items_per_order']),
      kitchenFailed: _i(j['kitchen_failed']),
      hourly: List.unmodifiable(hours),
      topDishes: rawTop is List
          ? List.unmodifiable([
              for (final e in rawTop)
                if (e is Map) CafeTopDish.fromJson(e.cast<String, dynamic>()),
            ])
          : const [],
    );
  }
}

/// Outcome of a cafe stats request: [stats] on success; [unsupported] when the server has no such endpoint
/// (404/501: old cloud, the kassa's Wi-Fi server); otherwise [error] is a short Uzbek message.
class CafeStatsFetch {
  const CafeStatsFetch.ok(CafeStats this.stats) : unsupported = false, error = null, sessionRevoked = false;
  const CafeStatsFetch.unsupported() : stats = null, unsupported = true, error = null, sessionRevoked = false;
  const CafeStatsFetch.fail(String this.error, {this.sessionRevoked = false}) : stats = null, unsupported = false;

  final CafeStats? stats;
  final bool unsupported;
  final String? error;
  final bool sessionRevoked;
}

/// `YYYY-MM-DD` of [t] in Asia/Tashkent (UTC+5, no DST).
String tashkentDay(DateTime t) {
  final d = t.toUtc().add(const Duration(hours: 5));
  String two(int n) => n.toString().padLeft(2, '0');
  return '${d.year}-${two(d.month)}-${two(d.day)}';
}

/// (from, to) of the last [days] Tashkent days, today included.
(String, String) cafeStatsRange(int days, {DateTime? now}) {
  final n = now ?? DateTime.now();
  final span = days < 1 ? 1 : days;
  return (tashkentDay(n.subtract(Duration(days: span - 1))), tashkentDay(n));
}

Future<CafeStatsFetch> fetchCafeStatsRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String from,
  required String to,
  Duration timeout = const Duration(seconds: 20),
}) async {
  try {
    final base = baseUrl.trim().replaceAll(RegExp(r'/+$'), '');
    final uri = Uri.parse('$base/api/v1/cafe/stats').replace(queryParameters: {'from': from, 'to': to});
    final resp = await client
        .get(uri, headers: {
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
        return const CafeStatsFetch.unsupported();
      case 401:
        return isSessionRevokedBody(resp.body)
            ? const CafeStatsFetch.fail(kSessionRevokedMessage, sessionRevoked: true)
            : const CafeStatsFetch.fail("Ruxsat yo'q. Qurilmani qayta ulang");
      default:
        return CafeStatsFetch.fail('Kafe statistikasi yuklanmadi (HTTP ${resp.statusCode})');
    }
    final body = jsonDecode(utf8.decode(resp.bodyBytes));
    if (body is! Map) return const CafeStatsFetch.fail("Server noto'g'ri javob berdi");
    return CafeStatsFetch.ok(CafeStats.fromJson(body.cast<String, dynamic>()));
  } on TimeoutException {
    return const CafeStatsFetch.fail("Javob kechikdi. Qayta urinib ko'ring");
  } on SocketException {
    return const CafeStatsFetch.fail("Internet yo'q yoki server bilan aloqa uzildi");
  } on http.ClientException {
    return const CafeStatsFetch.fail("Internet yo'q yoki server bilan aloqa uzildi");
  } on FormatException {
    return const CafeStatsFetch.fail("Server noto'g'ri javob berdi");
  }
}
