import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

import 'package:baribiz_mobile/core/services/analytics_api.dart';
import 'package:baribiz_mobile/features/analytics/analytics_format.dart';

http.Client _client(int status, Object body, {void Function(http.Request)? onReq}) =>
    MockClient((req) async {
      onReq?.call(req);
      return http.Response(jsonEncode(body), status,
          headers: {'content-type': 'application/json; charset=utf-8'});
    });

Future<AnalyticsResult<InsightsPage>> _insights(http.Client c, {bool ai = false}) =>
    fetchInsightsRequest(client: c, baseUrl: 'https://x.test/', token: 't', deviceId: 'd', ai: ai);

void main() {
  group('parsing', () {
    test('insights page with summary, insight and narrative', () async {
      late http.Request seen;
      final c = _client(200, {
        'window_days': 90,
        'total': 3,
        'insights': [
          {
            'type': 'dead_stock',
            'product_id': 'p1',
            'product_name': 'Sut',
            'severity': 'critical',
            'confidence': 'high',
            'title': 'Sut qotib qolgan',
            'action': 'Aksiya qiling',
            'impact_uzs': 120000,
          },
        ],
        'summary': {
          'products': 10,
          'by_status': {'fast': 2, 'dead': 1},
          'revenue': 5000000,
          'profit': 900000,
          'dead_stock_capital': 120000,
        },
        'narrative': {
          'source': 'template',
          'ai_status': 'quota_exceeded',
          'summary': 'Qisqa',
          'actions': [
            {'priority': 1, 'product_name': 'Sut', 'text': 'Aksiya'},
          ],
        },
      }, onReq: (r) => seen = r);
      final r = await _insights(c, ai: true);
      expect(r.ok, isTrue);
      final p = r.value!;
      expect(p.insights.single.impactUzs, 120000);
      expect(p.summary.byStatus['dead'], 1);
      expect(p.narrative!.isAi, isFalse);
      expect(p.narrative!.aiStatus, 'quota_exceeded');
      expect(seen.url.path, '/api/v1/analytics/insights');
      expect(seen.url.queryParameters['ai'], '1');
      expect(seen.headers['Authorization'], 'Bearer t');
    });

    test('product with null numbers does not crash', () async {
      final c = _client(200, {
        'window_days': 90,
        'total': 1,
        'items': [
          {
            'product_id': 'p1',
            'name': 'Non',
            'status': 'insufficient_data',
            'velocity_per_day': 0,
            'days_of_cover': null,
            'own_cycle_days': null,
            'days_since_last_sale': null,
            'margin_pct': null,
          },
        ],
      });
      final r = await fetchAnalyticsProductsRequest(
        client: c, baseUrl: 'https://x.test', token: 't', deviceId: 'd',
        statuses: ['dead', 'slow'], query: ' non ',
      );
      final p = r.value!.items.single;
      expect(p.hasEnoughData, isFalse);
      expect(p.daysOfCover, isNull);
      expect(p.unit, 'dona');
      expect(p.weekdayIndex, isEmpty);
    });

    test('what-if ok and refusal states', () async {
      final ok = await fetchWhatIfRequest(
        client: _client(200, {
          'status': 'ok',
          'confidence': 'low',
          'source': 'category_prior',
          'current_price': 10000,
          'new_price': 9000,
          'units_per_day': {'low': 3.0, 'high': 5.0},
          'units_per_day_now': 3,
          'profit_per_day': {'low': 1000, 'high': 2000},
          'profit_per_day_now': 1500,
          'assumptions': ['a'],
        }),
        baseUrl: 'https://x.test', token: 't', deviceId: 'd', productId: 'p1', price: 9000,
      );
      expect(ok.value!.isOk, isTrue);
      expect(ok.value!.unitsPerDay!.high, 5.0);
      final no = await fetchWhatIfRequest(
        client: _client(200, {'status': 'out_of_range', 'reason': 'x'}),
        baseUrl: 'https://x.test', token: 't', deviceId: 'd', productId: 'p1', price: 1,
      );
      expect(no.value!.isOk, isFalse);
      expect(no.value!.unitsPerDay, isNull);
    });
  });

  group('errors', () {
    test('plan_required, rate limit, not available, revoked', () async {
      expect((await _insights(_client(403, {'error': 'plan_required'}))).error,
          AnalyticsError.planRequired);
      expect((await _insights(_client(429, {'error': 'rate_limited'}))).error,
          AnalyticsError.rateLimited);
      expect((await _insights(_client(501, {'error': 'analytics_requires_postgresql'}))).error,
          AnalyticsError.notAvailable);
      expect((await _insights(_client(500, {'error': 'x'}))).error, AnalyticsError.server);
    });

    test('network failure and garbage body', () async {
      final down = MockClient((_) async => throw http.ClientException('down'));
      expect((await _insights(down)).error, AnalyticsError.network);
      final junk = MockClient((_) async => http.Response('not json', 200));
      expect((await _insights(junk)).error, AnalyticsError.badResponse);
    });
  });

  group('format', () {
    test('numbers', () {
      expect(fmtNum(3.2), '3.2');
      expect(fmtNum(12), '12');
      expect(fmtNum(0.456), '0.46');
      expect(fmtNum(1234.4), '1 234');
      expect(fmtNum(-2.5), '-2.5');
    });
    test('days and labels', () {
      expect(fmtDays(null), '—');
      expect(fmtDays(400), '1 yildan ortiq');
      expect(fmtDays(14), '14 kun');
      expect(statusLabel('insufficient_data'), "Ma'lumot yetarli emas");
      expect(trendLabel('up', 30.4), "O'sish (+30%)");
      expect(trendLabel('unknown', null), "Yetarli ma'lumot yo'q");
    });
    test('ranges', () {
      expect(fmtRangeSom(1000, 2500), "1 000 … 2 500 so'm");
    });
  });
}
