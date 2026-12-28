import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

import 'package:baribiz_mobile/core/services/cafe_stats_api.dart';

http.Client _client(int status, Object body, {void Function(http.Request)? onReq}) => MockClient((req) async {
  onReq?.call(req);
  return http.Response(
    body is String ? body : jsonEncode(body),
    status,
    headers: {'content-type': 'application/json; charset=utf-8'},
  );
});

Future<CafeStatsFetch> _fetch(http.Client c) => fetchCafeStatsRequest(
  client: c,
  baseUrl: 'https://x.test/',
  token: 't',
  deviceId: 'd',
  from: '2026-12-20',
  to: '2026-12-26',
);

final _full = <String, dynamic>{
  'from': '2026-12-20',
  'to': '2026-12-26',
  'orders': 3,
  'revenue_uzs': 114000,
  'avg_check_uzs': 38000,
  'service_charge_uzs': 6000,
  'profit_uzs': 51000,
  'dine_in': 1,
  'takeaway': 1,
  'delivery': 1,
  'items_qty': 6,
  'avg_items_per_order': 2,
  'kitchen_failed': 1,
  'hourly': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0],
  'top_dishes': [
    {'product_id': 'lavash', 'name': 'Lavash', 'qty': 3, 'revenue_uzs': 84000, 'profit_uzs': 39000},
    {'product_id': 'cola', 'name': 'Cola', 'qty': 3, 'revenue_uzs': 24000, 'profit_uzs': 12000},
  ],
};

void main() {
  group('CafeStats.fromJson', () {
    test('full server reply', () {
      final s = CafeStats.fromJson(_full);
      expect(s.from, '2026-12-20');
      expect(s.to, '2026-12-26');
      expect(s.orders, 3);
      expect(s.revenueUzs, 114000);
      expect(s.avgCheckUzs, 38000);
      expect(s.serviceChargeUzs, 6000);
      expect(s.profitUzs, 51000);
      expect([s.dineIn, s.takeaway, s.delivery], [1, 1, 1]);
      expect(s.itemsQty, 6);
      expect(s.avgItemsPerOrder, 2.0);
      expect(s.kitchenFailed, 1);
      expect(s.hourly.length, 24);
      expect(s.hourly[12], 2);
      expect(s.peakHour, 12);
      expect(s.share(s.dineIn), closeTo(1 / 3, 1e-9));
      expect(s.topDishes.length, 2);
      expect(s.topDishes.first.name, 'Lavash');
      expect(s.topDishes.first.qty, 3);
      expect(s.topDishes.first.revenueUzs, 84000);
      expect(s.topDishes.first.profitUzs, 39000);
    });

    test('missing, null and wrong-typed fields never crash', () {
      final s = CafeStats.fromJson({
        'orders': null,
        'revenue_uzs': 'x',
        'avg_items_per_order': 2.4,
        'hourly': [1, 'a', 3],
        'top_dishes': [
          'junk',
          {'name': 'Osh'},
        ],
      });
      expect(s.orders, 0);
      expect(s.revenueUzs, 0);
      expect(s.avgItemsPerOrder, 2.4);
      expect(s.hourly.length, 24);
      expect(s.hourly.sublist(0, 3), [1, 0, 3]);
      expect(s.topDishes.length, 1);
      expect(s.topDishes.single.name, 'Osh');
      expect(s.topDishes.single.qty, 0);
      expect(s.share(5), 0);

      final empty = CafeStats.fromJson(const {});
      expect(empty.hourly, List.filled(24, 0));
      expect(empty.peakHour, isNull);
      expect(empty.topDishes, isEmpty);
    });
  });

  group('fetchCafeStatsRequest', () {
    test('200 parses and sends from/to with auth', () async {
      late http.Request seen;
      final r = await _fetch(_client(200, _full, onReq: (q) => seen = q));
      expect(r.stats, isNotNull);
      expect(r.stats!.orders, 3);
      expect(r.unsupported, isFalse);
      expect(seen.url.path, '/api/v1/cafe/stats');
      expect(seen.url.queryParameters, {'from': '2026-12-20', 'to': '2026-12-26'});
      expect(seen.headers['Authorization'], 'Bearer t');
      expect(seen.headers['X-Device-ID'], 'd');
    });

    test('404 and 501 (old server) are unsupported, not an error', () async {
      for (final code in [404, 501]) {
        final r = await _fetch(_client(code, {'error': 'not found'}));
        expect(r.unsupported, isTrue, reason: '$code');
        expect(r.stats, isNull);
        expect(r.error, isNull);
      }
    });

    test('400, 500 and bad bodies are errors', () async {
      final bad = await _fetch(_client(400, {'error': 'range_too_long'}));
      expect(bad.unsupported, isFalse);
      expect(bad.error, contains('400'));
      final notJson = await _fetch(_client(200, 'not json'));
      expect(notJson.stats, isNull);
      expect(notJson.error, isNotNull);
      final list = await _fetch(_client(200, [1, 2]));
      expect(list.stats, isNull);
      expect(list.error, isNotNull);
    });
  });

  test('Tashkent date range', () {
    // 2026-12-26 20:30 UTC is already 27-dekabr 01:30 in Tashkent
    final now = DateTime.utc(2026, 12, 26, 20, 30);
    expect(tashkentDay(now), '2026-12-27');
    expect(cafeStatsRange(1, now: now), ('2026-12-27', '2026-12-27'));
    expect(cafeStatsRange(7, now: now), ('2026-12-21', '2026-12-27'));
    expect(cafeStatsRange(30, now: now).$1, '2026-11-28');
  });
}
