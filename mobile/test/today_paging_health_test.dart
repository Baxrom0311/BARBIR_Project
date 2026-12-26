import 'dart:convert';

import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/core/services/shifts_api.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/theme/app_theme.dart';
import 'package:baribiz_mobile/core/utils/today_summary.dart';
import 'package:baribiz_mobile/features/today/today_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

Map<String, dynamic> _reportJson({int costMissing = 0, int refundCount = 0}) => {
  'date': '2026-12-26',
  'timezone': 'Asia/Tashkent',
  'sales_total': 2500000,
  'receipts': 20,
  'refunds': refundCount > 0 ? 50000 : 0,
  'refund_count': refundCount,
  'net_total': 2450000,
  'profit': 400000,
  'cost_missing_lines': costMissing,
  'cash_total': 1500000,
  'card_total': 700000,
  'nasiya_total': 250000,
  'by_kassa': [
    {
      'kassa_no': 1,
      'receipts': 12,
      'sales_total': 1500000,
      'refunds': 0,
      'profit': 250000,
      'cash_total': 900000,
      'card_total': 400000,
      'nasiya_total': 200000,
    },
    {
      'kassa_no': 2,
      'receipts': 8,
      'sales_total': 1000000,
      'refunds': 50000,
      'profit': 150000,
      'cash_total': 600000,
      'card_total': 300000,
      'nasiya_total': 50000,
    },
  ],
};

Map<String, dynamic> _pj(int i) => {
  'id': 'p$i',
  'name': 'Tovar $i',
  'barcode': 'bc$i',
  'pack_qty': 6,
  'stock_qty': 10,
  'sale_price': 9000,
};

BariBizApiClient _api(Future<http.Response> Function(http.Request) h) =>
    BariBizApiClient(
      baseUrl: 'https://x.uz',
      syncToken: 't',
      deviceId: 'd',
      client: MockClient(h),
    );

class _EmptyShifts implements ShiftsSource {
  @override
  Future<ShiftsResult<ShiftsPage>> fetchShifts({
    String? status,
    String? cursor,
  }) async => const ShiftsResult.ok(ShiftsPage(shifts: [], nextCursor: null));
  @override
  Future<ShiftsResult<ShiftsSummary>> fetchShiftsSummary() async =>
      ShiftsResult.ok(ShiftsSummary.fromJson(const {}));
  @override
  Future<ShiftsResult<ShiftView>> fetchShiftDetail(String id) async =>
      const ShiftsResult.fail(ShiftsError.notFound);
  @override
  Future<ShiftsResult<ShiftView>> acceptHandover(String id, int c) async =>
      const ShiftsResult.fail(ShiftsError.notFound);
}

void main() {
  group('A: /reports/today', () {
    test('parses the report and by_kassa', () async {
      final r = await fetchTodayReportRequest(
        client: MockClient((req) async {
          expect(req.url.path, '/api/v1/reports/today');
          return http.Response(jsonEncode(_reportJson(costMissing: 3)), 200);
        }),
        baseUrl: 'https://x.uz',
        token: 't',
        deviceId: 'd',
      );
      expect(r.ok, isTrue);
      final v = r.value!;
      expect(v.salesTotal, 2500000);
      expect(v.receipts, 20);
      expect(v.profit, 400000);
      expect(v.costMissingLines, 3);
      expect(v.cashTotal + v.cardTotal + v.nasiyaTotal, v.netTotal);
      expect(v.byKassa.map((k) => k.kassaNo), [1, 2]);
      expect(v.byKassa[1].refunds, 50000);
    });

    test('404, 501, non-report body and network error are failures', () async {
      for (final status in [404, 501]) {
        final r = await fetchTodayReportRequest(
          client: MockClient((_) async => http.Response('{}', status)),
          baseUrl: 'https://x.uz',
          token: 't',
          deviceId: 'd',
        );
        expect(r.ok, isFalse, reason: '$status');
      }
      final odd = await fetchTodayReportRequest(
        client: MockClient((_) async => http.Response('{"shifts":[]}', 200)),
        baseUrl: 'https://x.uz',
        token: 't',
        deviceId: 'd',
      );
      expect(odd.ok, isFalse);
      final net = await fetchTodayReportRequest(
        client: MockClient((_) async => throw http.ClientException('down')),
        baseUrl: 'https://x.uz',
        token: 't',
        deviceId: 'd',
      );
      expect(net.error, ShiftsError.network);
    });

    test('summaryFromReport keeps open-shift numbers from shifts', () {
      final rep = TodayReport.tryParse(_reportJson())!;
      const shifts = TodaySummary(
        sales: 1,
        salesCount: 1,
        profit: 1,
        openShifts: 2,
        cashInDrawers: 777,
        shiftCount: 3,
      );
      final s = summaryFromReport(rep, shifts);
      expect(s.sales, 2500000);
      expect(s.salesCount, 20);
      expect(s.profit, 400000);
      expect(s.openShifts, 2);
      expect(s.cashInDrawers, 777);
      expect(costMissingNote(0), isNull);
      expect(costMissingNote(4), "4 qatorda tannarx yo'q");
    });

    Future<void> pump(
      WidgetTester tester,
      Future<ShiftsResult<TodayReport>> Function() fetch,
    ) async {
      SharedPreferences.setMockInitialValues({});
      FlutterSecureStorage.setMockInitialValues({});
      final c = AppController();
      await c.init(skipAuthForTest: true);
      tester.view.physicalSize = const Size(412, 915);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          theme: BariBizTheme.light(),
          home: TodayScreen(
            controller: c,
            source: _EmptyShifts(),
            reportFetcher: fetch,
            clock: () => DateTime.utc(2026, 12, 26, 8),
            onJump: (_) {},
          ),
        ),
      );
      await tester.pumpAndSettle();
    }

    testWidgets('report is shown without the taxminiy marker', (tester) async {
      await pump(
        tester,
        () async => ShiftsResult.ok(
          TodayReport.tryParse(_reportJson(costMissing: 3, refundCount: 1))!,
        ),
      );
      expect(find.text("2 500 000 so'm"), findsOneWidget);
      expect(find.text('20 ta chek'), findsOneWidget);
      expect(find.byKey(const Key('today-approx')), findsNothing);
      expect(find.byKey(const Key('today-kassa-1')), findsOneWidget);
      expect(find.byKey(const Key('today-kassa-2')), findsOneWidget);
      expect(find.byKey(const Key('today-refunds')), findsOneWidget);
      expect(find.text("3 qatorda tannarx yo'q"), findsOneWidget);
    });

    testWidgets('fallback on 404 shows the marker and no report rows', (
      tester,
    ) async {
      await pump(
        tester,
        () async => const ShiftsResult.fail(ShiftsError.notFound),
      );
      expect(find.byKey(const Key('today-approx')), findsOneWidget);
      expect(find.text('taxminiy'), findsOneWidget);
      expect(find.byKey(const Key('today-cash')), findsNothing);
      expect(find.byKey(const Key('today-cost-missing')), findsNothing);
      expect(find.byKey(const Key('today-error')), findsNothing);
    });

    testWidgets('a throwing fetcher also falls back', (tester) async {
      await pump(tester, () async => throw Exception('boom'));
      expect(find.byKey(const Key('today-approx')), findsOneWidget);
    });
  });

  group('B: catalog paging', () {
    test('follows X-Next-Cursor until absent, no duplicates', () async {
      final seen = <String?>[];
      final r = await _api((req) async {
        expect(req.url.path, '/api/v1/products');
        final after = req.url.queryParameters['after'];
        seen.add(after);
        if (after == null) {
          return http.Response(
            jsonEncode([for (var i = 0; i < 3; i++) _pj(i)]),
            200,
            headers: {'X-Next-Cursor': 'c1'},
          );
        }
        if (after == 'c1') {
          return http.Response(
            jsonEncode([for (var i = 2; i < 5; i++) _pj(i)]),
            200,
            headers: {'x-next-cursor': 'c2'},
          );
        }
        return http.Response(jsonEncode([_pj(5)]), 200);
      }).fetchCatalog();
      expect(seen, [null, 'c1', 'c2']);
      expect(r.complete, isTrue);
      expect(r.products.map((p) => p.id), ['p0', 'p1', 'p2', 'p3', 'p4', 'p5']);
    });

    test('a repeated cursor stops paging and falls back to the snapshot',
        () async {
      var productCalls = 0;
      final r = await _api((req) async {
        if (req.url.path == '/api/v1/products') {
          productCalls++;
          return http.Response(
            jsonEncode([_pj(productCalls)]),
            200,
            headers: {'X-Next-Cursor': 'same'},
          );
        }
        expect(req.url.path, '/api/v1/restore/snapshot');
        return http.Response(
          jsonEncode({
            'items': [_pj(1), _pj(2), _pj(3)],
            'more': false,
            'next_cursor': '',
          }),
          200,
        );
      }).fetchCatalog();
      expect(productCalls, 2);
      expect(r.complete, isTrue);
      expect(r.products, hasLength(3));
    });

    test('repeated cursor without a snapshot is incomplete, not an exception',
        () async {
      final r = await _api((req) async {
        if (req.url.path == '/api/v1/products') {
          return http.Response(
            jsonEncode([_pj(1)]),
            200,
            headers: {'X-Next-Cursor': 'same'},
          );
        }
        return http.Response('nope', 404);
      }).fetchCatalog();
      expect(r.complete, isFalse);
      expect(r.products, isNotEmpty);
    });

    test('stops after 200 pages', () async {
      var calls = 0;
      final r = await _api((req) async {
        if (req.url.path == '/api/v1/products') {
          calls++;
          return http.Response(
            jsonEncode([_pj(calls)]),
            200,
            headers: {'X-Next-Cursor': 'c$calls'},
          );
        }
        return http.Response('nope', 404);
      }).fetchCatalog();
      expect(calls, 200);
      expect(r.complete, isFalse);
    });

    test('a failing later page falls back instead of throwing', () async {
      final r = await _api((req) async {
        if (req.url.path == '/api/v1/products') {
          if (req.url.queryParameters['after'] == null) {
            return http.Response(
              jsonEncode([_pj(1)]),
              200,
              headers: {'X-Next-Cursor': 'c1'},
            );
          }
          return http.Response('boom', 500);
        }
        return http.Response('nope', 404);
      }).fetchCatalog();
      expect(r.complete, isFalse);
      expect(r.products.map((p) => p.id), ['p1']);
    });
  });

  group('C: health 503', () {
    test('503 with db_status down reports the database problem', () async {
      final h = await _api(
        (_) async =>
            http.Response('{"status":"degraded","db_status":"down"}', 503),
      ).checkHealth();
      expect(h.ok, isFalse);
      expect(h.dbStatus, 'down');
      expect(h.error, 'server baza ishlamayapti');
    });

    test('503 with a non-JSON body does not throw', () async {
      final h = await _api(
        (_) async => http.Response('<html>bad gateway</html>', 503),
      ).checkHealth();
      expect(h.ok, isFalse);
      expect(h.dbStatus, 'down');
      expect(h.error, isNotNull);
    });

    test('200 still parses and other codes stay generic', () async {
      final ok = await _api(
        (_) async => http.Response('{"status":"ok","db_status":"ok"}', 200),
      ).checkHealth();
      expect(ok.ok, isTrue);
      final bad = await _api((_) async => http.Response('', 500)).checkHealth();
      expect(bad.ok, isFalse);
      expect(bad.error, 'HTTP 500');
    });
  });

  group('D: product edit payload', () {
    test('edit omits is_active, new product and archive keep it', () async {
      SharedPreferences.setMockInitialValues({});
      FlutterSecureStorage.setMockInitialValues({});
      final c = AppController();
      await c.init(skipAuthForTest: true);
      final added = await c.upsertProduct(
        name: 'Chortoq 0.5L',
        barcode: '4780099911122',
        category: 'Suv',
        packQty: 6,
        stockQty: 0,
        minStockQty: 6,
        costPrice: 8000,
        salePrice: 12000,
        isMarked: false,
      );
      List<Map<String, dynamic>> upserts() => [
        for (final e in c.outbox)
          if (e.eventType == 'product_upsert') e.payload,
      ];
      expect(upserts().last['is_active'], isTrue);

      await c.upsertProduct(
        id: added.id,
        name: 'Chortoq 0.5L',
        barcode: '4780099911122',
        category: 'Suv',
        packQty: 6,
        stockQty: 0,
        minStockQty: 6,
        costPrice: 8000,
        salePrice: 13000,
        isMarked: false,
      );
      final edit = upserts().last;
      expect(edit.containsKey('is_active'), isFalse);
      expect(edit.containsKey('stock_qty'), isFalse);
      expect(edit['sale_price'], 13000);

      await c.deleteProduct(c.findExistingByBarcode('4780099911122')!);
      expect(upserts().last['is_active'], isFalse);
    });
  });
}
