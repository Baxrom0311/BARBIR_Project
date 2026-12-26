import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/theme/app_theme.dart';
import 'package:baribiz_mobile/core/utils/stocktake_code.dart';
import 'package:baribiz_mobile/features/stocktake/stocktake_screen.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/stocktake.dart';
import 'package:flutter/material.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

Product _product(
  String id,
  String barcode, {
  String? packBarcode,
  int packQty = 6,
  int stock = 24,
  int cost = 9000,
}) => Product(
  id: id,
  name: 'Tovar $id',
  barcode: barcode,
  packBarcode: packBarcode,
  category: 'Suv',
  packQty: packQty,
  stockQty: stock,
  minStockQty: 6,
  costPrice: cost,
  salePrice: 12000,
  isMarked: false,
  isActive: true,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
);

const _marked = '0104780012345678215ABCdef123\x1d93ABCD';

Future<AppController> _controller() async {
  final c = AppController();
  await c.init(skipAuthForTest: true);
  return c;
}

Future<AppController> _seeded() async {
  SharedPreferences.setMockInitialValues({});
  FlutterSecureStorage.setMockInitialValues({});
  final c = await _controller();
  c.products = [
    _product('p1', '4780012345678', packBarcode: '4780012345679'),
    _product('p2', '4780099900001', stock: 10, cost: 1000),
    _product('p3', '4780099900002', stock: 7),
  ];
  return c;
}

void main() {
  test('pack math: packs * pack_qty + units', () async {
    expect(stocktakeTotalUnits(packs: 6, units: 2, packQty: 6), 38);
    expect(stocktakeTotalUnits(packs: 2, units: 0, packQty: 24), 48);
    expect(stocktakeTotalUnits(packs: 3, units: 1, packQty: 0), 4);

    final c = await _seeded();
    await c.startStocktake();
    final p = c.products.first;
    await c.addStocktakeCount(product: p, packs: 3, units: 2);
    await c.addStocktakeCount(product: p, packs: 0, units: 1);
    final item = c.stocktake!.itemFor('p1')!;
    expect(item.countedQty, 21);
    expect(item.expectedQty, 24);
    expect(item.diffQty, -3);
    expect(item.diffValueUzs, -27000);
    await expectLater(
      c.addStocktakeCount(product: p, packs: -1, units: 0),
      throwsException,
    );
  });

  test('GTIN: AI (01) is extracted and matched as EAN-13', () async {
    final code = parseStocktakeCode(_marked);
    expect(code.candidates.first, '4780012345678');
    expect(code.candidates, contains('04780012345678'));
    expect(code.markingKey, '0104780012345678215ABCdef123');
    // FNC1 / symbology prefixes do not change the identity.
    expect(parseStocktakeCode('\x1d$_marked').markingKey, code.markingKey);
    expect(parseStocktakeCode(']d2$_marked').markingKey, code.markingKey);
    // GTIN without a serial is not unique.
    final noSerial = parseStocktakeCode('0104780012345678');
    expect(noSerial.candidates.first, '4780012345678');
    expect(noSerial.markingKey, isNull);
    // A real GTIN-14 (non-zero indicator) stays 14 digits.
    expect(gtinCandidates('14780012345675'), ['14780012345675']);
    expect(parseStocktakeCode('4780012345678').candidates, ['4780012345678']);

    final c = await _seeded();
    expect(c.resolveStocktakeCode(_marked)!.product.id, 'p1');
    final pack = c.resolveStocktakeCode('4780012345679')!;
    expect(pack.matchedPackBarcode, isTrue);
    expect(c.resolveStocktakeCode('0000000000000'), isNull);
  });

  test('the same DataMatrix code is never counted twice', () async {
    final c = await _seeded();
    await c.startStocktake();
    final first = c.resolveStocktakeCode(_marked)!;
    expect(first.alreadyCounted, isFalse);
    expect(
      await c.addStocktakeCount(
        product: first.product,
        packs: 0,
        units: 1,
        markingKey: first.markingKey,
      ),
      isTrue,
    );
    expect(c.resolveStocktakeCode(_marked)!.alreadyCounted, isTrue);
    expect(
      await c.addStocktakeCount(
        product: first.product,
        packs: 0,
        units: 1,
        markingKey: first.markingKey,
      ),
      isFalse,
    );
    expect(c.stocktake!.itemFor('p1')!.countedQty, 1);

    // Another serial of the same product adds up.
    final other = c.resolveStocktakeCode('010478001234567821ZZZ999\x1d93ABCD')!;
    expect(other.alreadyCounted, isFalse);
    await c.addStocktakeCount(
      product: other.product,
      packs: 0,
      units: 1,
      markingKey: other.markingKey,
    );
    expect(c.stocktake!.itemFor('p1')!.countedQty, 2);

    // Removing the line frees its codes.
    await c.removeStocktakeItem('p1');
    expect(c.resolveStocktakeCode(_marked)!.alreadyCounted, isFalse);
  });

  test(
    'finish queues inventory_audit with the server JSON field names',
    () async {
      final c = await _seeded();
      await c.startStocktake();
      final auditId = c.stocktake!.id;
      await c.addStocktakeCount(product: c.products[0], packs: 3, units: 4);
      await c.addStocktakeCount(product: c.products[1], packs: 2, units: 0);
      // Stock changes while counting: the servers and the cache apply a delta.
      c.products[0] = c.products[0].copyWith(stockQty: 20);
      await c.finishStocktake();

      final ev = c.outbox.single;
      expect(ev.eventType, 'inventory_audit');
      expect(ev.id, 'ev-$auditId');
      expect(ev.entityId, auditId);
      expect(ev.payload.keys.toSet(), {
        'id',
        'title',
        'auditor_name',
        'total_products',
        'counted_products',
        'discrepancy_count',
        'total_diff_value_uzs',
        'notes',
        'created_at',
        'items',
      });
      expect(ev.payload['id'], auditId);
      expect(ev.payload['total_products'], 3);
      expect(ev.payload['counted_products'], 2);
      expect(ev.payload['discrepancy_count'], 2);
      expect(ev.payload['total_diff_value_uzs'], -2 * 9000 + 2 * 1000);
      final items = ev.payload['items'] as List;
      expect(items, hasLength(2), reason: 'uncounted p3 must not be sent');
      final p1 = items.cast<Map<String, dynamic>>().firstWhere(
        (i) => i['product_id'] == 'p1',
      );
      expect(p1, {
        'product_id': 'p1',
        'product_name': 'Tovar p1',
        'barcode': '4780012345678',
        'pack_qty': 6,
        'expected_qty': 24,
        'counted_qty': 22,
        'diff_qty': -2,
        'unit_cost': 9000,
        'diff_value_uzs': -18000,
      });

      int stock(String id) => c.products.firstWhere((p) => p.id == id).stockQty;
      expect(stock('p1'), 18); // 20 + (22 - 24)
      expect(stock('p2'), 12);
      expect(stock('p3'), 7);
      expect(c.stocktake, isNull);
      expect(c.movements.first.id, 'au-$auditId');
      expect(c.movements.first.kind, 'inventar');
      await expectLater(c.finishStocktake(), throwsException);
    },
  );

  test('draft survives an app restart and disappears after discard', () async {
    final c = await _seeded();
    await c.startStocktake();
    final scan = c.resolveStocktakeCode(_marked)!;
    await c.addStocktakeCount(
      product: scan.product,
      packs: 1,
      units: 1,
      markingKey: scan.markingKey,
    );

    final restarted = await _controller();
    expect(restarted.stocktake!.id, c.stocktake!.id);
    final item = restarted.stocktake!.items.single;
    expect(item.countedQty, 7);
    expect(item.expectedQty, 24);
    expect(restarted.stocktake!.hasMarking(scan.markingKey!), isTrue);

    await restarted.discardStocktake();
    expect((await _controller()).stocktake, isNull);
  });

  test('a draft already queued is not restored (no double submit)', () async {
    final c = await _seeded();
    await c.startStocktake();
    await c.addStocktakeCount(product: c.products[0], packs: 1, units: 0);
    final prefs = await SharedPreferences.getInstance();
    final leftover = prefs.getString('baribiz_stocktake_draft')!;
    await c.finishStocktake();
    await prefs.setString('baribiz_stocktake_draft', leftover);
    expect((await _controller()).stocktake, isNull);
  });

  testWidgets('screen flow: start, search, blok + dona, finish', (
    tester,
  ) async {
    final c = await _seeded();
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(
      MaterialApp(
        theme: BariBizTheme.light(),
        home: Builder(
          builder: (context) => TextButton(
            onPressed: () => Navigator.of(context).push<void>(
              MaterialPageRoute(builder: (_) => StocktakeScreen(controller: c)),
            ),
            child: const Text('open'),
          ),
        ),
      ),
    );
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    // The draft starts by itself when the screen opens (no start screen).
    expect(find.text('SANOQNI BOSHLASH'), findsNothing);
    expect(c.stocktake, isNotNull);

    await tester.enterText(find.byType(TextField), 'Tovar p1');
    await tester.pump();
    await tester.tap(find.widgetWithText(ListTile, 'Tovar p1'));
    await tester.pumpAndSettle();
    // Steppers instead of the system keyboard: 3 blok + 2 dona (6 per blok) = 20.
    // The sheet scrolls on a 320x640 phone: bring each button into view before tapping it.
    for (var i = 0; i < 3; i++) {
      await tester.ensureVisible(find.byKey(const Key('stocktake-packs-plus')));
      await tester.tap(find.byKey(const Key('stocktake-packs-plus')));
      await tester.pump();
    }
    for (var i = 0; i < 2; i++) {
      await tester.ensureVisible(find.byKey(const Key('stocktake-units-plus')));
      await tester.tap(find.byKey(const Key('stocktake-units-plus')));
      await tester.pump();
    }
    await tester.pump();
    expect(find.text('Jami: 20 dona'), findsOneWidget);
    await tester.tap(find.text("QO'SHISH"));
    await tester.pumpAndSettle();

    expect(find.textContaining('Farq: -4 dona'), findsOneWidget);
    await tester.tap(find.text('YAKUNLASH'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Sanaldi: 1 / 3 ta tovar'), findsOneWidget);
    await tester.tap(find.text('Yakunlash'));
    await tester.pumpAndSettle();

    expect(c.outbox.single.eventType, 'inventory_audit');
    expect(find.text('open'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}
