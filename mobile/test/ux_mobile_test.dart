import 'dart:convert';

import 'package:baribiz_mobile/core/services/shifts_api.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/theme/app_theme.dart';
import 'package:baribiz_mobile/core/utils/delivery_session.dart';
import 'package:baribiz_mobile/core/utils/qty_math.dart';
import 'package:baribiz_mobile/core/utils/supplier_memory.dart';
import 'package:baribiz_mobile/core/utils/today_summary.dart';
import 'package:baribiz_mobile/core/widgets/qty_stepper.dart';
import 'package:baribiz_mobile/features/inventory/barcode_scanner_screen.dart';
import 'package:baribiz_mobile/features/shell/app_shell.dart';
import 'package:baribiz_mobile/features/shifts/shift_accept_pad.dart';
import 'package:baribiz_mobile/features/today/today_screen.dart';
import 'package:baribiz_mobile/features/warehouse/delivery_session_screen.dart';
import 'package:baribiz_mobile/features/warehouse/quick_price_sheet.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/sync_event.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

Product _product(
  String id, {
  int packQty = 6,
  int stock = 24,
  int minStock = 6,
  int cost = 9000,
  int sale = 12000,
}) => Product(
  id: id,
  name: 'Tovar $id',
  barcode: '47800$id',
  category: 'Suv',
  packQty: packQty,
  stockQty: stock,
  minStockQty: minStock,
  costPrice: cost,
  salePrice: sale,
  isMarked: false,
  isActive: true,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
);

Future<AppController> _controller({http.Client? client}) async {
  final c = AppController(httpClient: client);
  await c.init(skipAuthForTest: true);
  return c;
}

Future<AppController> _seeded({http.Client? client}) async {
  SharedPreferences.setMockInitialValues({});
  FlutterSecureStorage.setMockInitialValues({});
  final c = await _controller(client: client);
  c.products = [_product('p1'), _product('p2', stock: 100)];
  return c;
}

/// A server that answers every shifts request with an empty, valid page.
http.Client _quietServer() => MockClient(
  (_) async => http.Response(
    jsonEncode({'shifts': <Object>[], 'next_cursor': null}),
    200,
    headers: {'content-type': 'application/json'},
  ),
);

Map<String, dynamic> _shiftJson({
  String id = 's1',
  String status = 'closed',
  String handover = 'pending',
  String? opened,
  String? closed,
  int cash = 0,
  int card = 0,
  int debt = 0,
  int count = 0,
  int profit = 0,
  int expected = 0,
  int actual = 0,
  bool counted = true,
}) => {
  'id': id,
  'shift_number': 129,
  'cashier_name': 'Dilnoza',
  'opened_at': opened,
  'closed_at': closed,
  'expected_cash': expected,
  'actual_cash': actual,
  'cash_diff': actual - expected,
  'total_cash_sales': cash,
  'total_card_sales': card,
  'total_debt_sales': debt,
  'total_sales_count': count,
  'net_profit': profit,
  'status': status,
  'handover_status': handover,
  'counted': counted,
};

ShiftView _shift({
  String id = 's1',
  String status = 'closed',
  String handover = 'pending',
  String? opened,
  String? closed,
  int cash = 0,
  int card = 0,
  int debt = 0,
  int count = 0,
  int profit = 0,
  int expected = 0,
  int actual = 0,
  bool counted = true,
}) => ShiftView.fromJson(
  _shiftJson(
    id: id,
    status: status,
    handover: handover,
    opened: opened,
    closed: closed,
    cash: cash,
    card: card,
    debt: debt,
    count: count,
    profit: profit,
    expected: expected,
    actual: actual,
    counted: counted,
  ),
);

class _FakeShifts implements ShiftsSource {
  _FakeShifts(this.shifts, {this.pending = 0});
  final List<ShiftView> shifts;
  final int pending;
  final int forgotten = 0;
  final accepted = <String, int>{};

  @override
  Future<ShiftsResult<ShiftsPage>> fetchShifts({
    String? status,
    String? cursor,
  }) async => ShiftsResult.ok(ShiftsPage(shifts: shifts, nextCursor: null));

  @override
  Future<ShiftsResult<ShiftsSummary>> fetchShiftsSummary() async =>
      ShiftsResult.ok(
        ShiftsSummary.fromJson({
          'pending_handover': pending,
          'forgotten_open': forgotten,
          'big_diff': 0,
        }),
      );

  @override
  Future<ShiftsResult<ShiftView>> fetchShiftDetail(String id) async =>
      ShiftsResult.ok(_shift(id: id));

  @override
  Future<ShiftsResult<ShiftView>> acceptHandover(String id, int cash) async {
    accepted[id] = cash;
    return ShiftsResult.ok(_shift(id: id, handover: 'accepted'));
  }
}

void _phone(WidgetTester tester) {
  tester.view.physicalSize = const Size(412, 915);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
}

/// A page with one button that opens [child] as a route (so popping it has somewhere to go).
Widget _host(Widget child) => MaterialApp(
  theme: BariBizTheme.light(),
  home: Builder(
    builder: (context) => TextButton(
      onPressed: () =>
          Navigator.of(context).push<void>(MaterialPageRoute(builder: (_) => child)),
      child: const Text('open'),
    ),
  ),
);

void main() {
  group('stepper math', () {
    test('stepQty stays inside the limits', () {
      expect(stepQty(5, 1), 6);
      expect(stepQty(0, -1), 0);
      expect(stepQty(5, 12), 17);
      expect(stepQty(999990, 12), kMaxStepperQty);
      expect(stepQty(3, 10, max: 8), 8);
    });

    test('foldPacks moves full blok out of the loose dona', () {
      expect(foldPacks(2, 14, 6), (packs: 4, units: 2));
      expect(foldPacks(1, 5, 6), (packs: 1, units: 5));
      expect(foldPacks(0, 12, 6), (packs: 2, units: 0));
      // A pack size of 1 never folds.
      expect(foldPacks(0, 7, 1), (packs: 0, units: 7));
      // The total never changes.
      final f = foldPacks(3, 40, 24);
      expect(totalBaseUnits(f.packs, f.units, 24), totalBaseUnits(3, 40, 24));
    });

    test('chips: +1 +6 +12 plus the pack size', () {
      expect(donaChips(1), [1, 6, 12]);
      expect(donaChips(6), [1, 6, 12]);
      expect(donaChips(24), [1, 6, 12, 24]);
      expect(donaChips(20), [1, 6, 12, 20]);
      expect(donaChips(200), [1, 6, 12]);
      expect(blokChips(), [1, 5, 10]);
    });

    test('margin percent over cost', () {
      expect(marginPercent(12000, 9000), 33.3);
      expect(marginPercent(9000, 9000), 0);
      expect(marginPercent(8000, 9000), -11.1);
      expect(marginPercent(5000, 0), isNull);
    });

    testWidgets('QtyStepper: plus, minus, chips and the typed value', (
      tester,
    ) async {
      var value = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) => QtyStepper(
                keyPrefix: 's',
                label: 'Dona',
                value: value,
                max: 50,
                chips: const [1, 6, 12],
                onChanged: (v) => setState(() => value = v),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.byKey(const Key('s-plus')));
      await tester.pump();
      expect(value, 1);
      await tester.tap(find.byKey(const Key('s-chip-6')));
      await tester.pump();
      expect(value, 7);
      await tester.tap(find.byKey(const Key('s-minus')));
      await tester.pump();
      expect(value, 6);
      for (var i = 0; i < 5; i++) {
        await tester.tap(find.byKey(const Key('s-chip-12')));
        await tester.pump();
      }
      expect(value, 50, reason: 'clamped to max');

      await tester.tap(find.byKey(const Key('s-value')));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('s-input')), '23');
      await tester.tap(find.text('OK'));
      await tester.pumpAndSettle();
      expect(value, 23);
    });
  });

  group('supplier memory', () {
    test('most recent first, case-insensitive, at most 5', () {
      var r = <String>[];
      for (final n in ['A', 'B', 'C', 'D', 'E', 'F']) {
        r = rememberSupplier(r, n);
      }
      expect(r, ['F', 'E', 'D', 'C', 'B']);
      expect(rememberSupplier(r, ' c '), ['c', 'F', 'E', 'D', 'B']);
      expect(rememberSupplier(r, 'f'), ['f', 'E', 'D', 'C', 'B']);
    });

    test('empty and generic names are not remembered', () {
      expect(rememberSupplier(['A'], '   '), ['A']);
      expect(rememberSupplier(['A'], kGenericSupplier), ['A']);
      expect(rememberSupplier(['A'], "umumiy ta'minotchi"), ['A']);
      expect(initialSupplier(const []), kGenericSupplier);
      expect(initialSupplier(['Ali', 'Bobur']), 'Ali');
    });

    test('the controller remembers suppliers across restarts', () async {
      final c = await _seeded();
      Future<void> intake(String supplier) => c.recordQuickIntake(
        product: c.products[0],
        supplierName: supplier,
        packsQty: 1,
        unitsQty: 0,
        enteredAsPackCost: true,
        enteredPrice: 54000,
        paidUzs: 54000,
      );
      await intake('Ali Opa');
      await intake('Bobur');
      expect(c.recentSuppliers, ['Bobur', 'Ali Opa']);
      await intake('  ali   opa ');
      expect(c.recentSuppliers, ['ali opa', 'Bobur']);
      await intake('');
      expect(c.recentSuppliers, ['ali opa', 'Bobur']);
      // The outbox payload is unchanged by the memory.
      expect(c.outbox.last.payload['supplier_name'], "Umumiy ta'minotchi");

      final again = await _controller();
      expect(again.recentSuppliers, ['ali opa', 'Bobur']);
    });
  });

  group('delivery session', () {
    test('lines accumulate, same product adds on, undo subtracts', () {
      final s = DeliverySession(supplier: 'Ali');
      final p = _product('p1');
      final line = DeliveryLine(
        intakeId: 'in-1',
        product: p,
        packs: 1,
        units: 0,
        enteredAsPackCost: true,
        enteredPrice: 54000,
      );
      s.add(line);
      expect(s.totalCost, 54000);
      expect(s.totalBase, 6);
      s.add(
        DeliveryLine(
          intakeId: 'in-2',
          product: p,
          packs: 1,
          units: 0,
          enteredAsPackCost: true,
          enteredPrice: 54000,
        ),
      );
      expect(s.lines, hasLength(1), reason: 'merged into the first line');
      expect(s.lines.single.packs, 2);
      expect(s.totalCost, 108000);
      expect(s.totalBase, 12);

      final q = _product('p2', packQty: 1, cost: 1000);
      s.add(
        DeliveryLine(
          intakeId: 'in-3',
          product: q,
          packs: 0,
          units: 5,
          enteredAsPackCost: false,
          enteredPrice: 1000,
        ),
      );
      expect(s.lines, hasLength(2));
      expect(s.totalCost, 113000);
      expect(s.totalBase, 17);

      s.subtract('p1', packs: 1);
      expect(s.lineFor('p1')!.packs, 1);
      s.subtract('p1', packs: 1);
      expect(s.lineFor('p1'), isNull, reason: 'an emptied line goes away');
      expect(s.totalCost, 5000);
      s.remove('in-3');
      expect(s.isEmpty, isTrue);
      expect(s.totalCost, 0);
    });

    test('a pack price is split per dona for loose units', () {
      final s = DeliverySession();
      s.add(
        DeliveryLine(
          intakeId: 'in-1',
          product: _product('p1'),
          packs: 2,
          units: 3,
          enteredAsPackCost: true,
          enteredPrice: 54000,
        ),
      );
      // 2 blok x 54000 + 3 dona x 9000
      expect(s.totalCost, 108000 + 27000);
      expect(s.totalBase, 15);
    });

    test('one confirm books every line, once', () async {
      final c = await _seeded();
      final session = DeliverySession(supplier: 'Karim');
      session.add(
        DeliveryLine(
          intakeId: 'in-a',
          product: c.products[0],
          packs: 2,
          units: 0,
          enteredAsPackCost: true,
          enteredPrice: 54000,
        ),
      );
      session.add(
        DeliveryLine(
          intakeId: 'in-b',
          product: c.products[1],
          packs: 1,
          units: 2,
          enteredAsPackCost: true,
          enteredPrice: 60000,
        ),
      );
      final booked = await c.recordDeliverySession(
        lines: session.lines,
        supplierName: 'Karim',
      );
      expect(booked, 2);
      expect(c.outbox.map((e) => e.eventType), [
        'stock_intake',
        'stock_intake',
      ]);
      expect(c.outbox[0].payload['supplier_name'], 'Karim');
      expect(c.outbox[0].payload['total_base_qty'], 12);
      expect(c.outbox[0].payload['paid_uzs'], 108000);
      expect(c.outbox[1].payload['total_base_qty'], 8);
      expect(c.products[0].stockQty, 36);
      expect(c.products[1].stockQty, 108);
      expect(c.recentSuppliers, ['Karim']);

      // A repeated confirm (double tap) books nothing more.
      expect(
        await c.recordDeliverySession(
          lines: session.lines,
          supplierName: 'Karim',
        ),
        0,
      );
      expect(c.outbox, hasLength(2));
    });

    test('"qarzga" books every line unpaid', () async {
      final c = await _seeded();
      await c.recordDeliverySession(
        lines: [
          DeliveryLine(
            intakeId: 'in-a',
            product: c.products[0],
            packs: 1,
            units: 0,
            enteredAsPackCost: true,
            enteredPrice: 54000,
          ),
        ],
        supplierName: 'Karim',
        paidInFull: false,
      );
      expect(c.outbox.single.payload['paid_uzs'], 0);
      expect(c.outbox.single.payload['debt_uzs'], 54000);
    });

    testWidgets('screen: search, add, plus, one confirm', (tester) async {
      final c = await _seeded();
      await c.rememberSupplierName('Ali Opa');
      _phone(tester);
      await tester.pumpWidget(_host(DeliverySessionScreen(controller: c)));
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();

      // The last supplier is preselected and offered as a chip.
      final supplier = tester.widget<TextField>(
        find.byKey(const Key('delivery-supplier')),
      );
      expect(supplier.controller!.text, 'Ali Opa');
      expect(find.byKey(const Key('supplier-chip-Ali Opa')), findsOneWidget);
      expect(find.byKey(const Key('delivery-confirm')), findsOneWidget);

      await tester.enterText(
        find.byKey(const Key('delivery-search')),
        'Tovar p1',
      );
      await tester.pump();
      await tester.tap(find.byKey(const Key('delivery-match-p1')));
      await tester.pumpAndSettle();
      expect(
        find.text("Jami: 54 000 so'm • 6 dona"),
        findsOneWidget,
        reason: 'one blok at the last cost price',
      );
      await tester.tap(find.byKey(const Key('line-plus-p1')));
      await tester.pump();
      expect(find.text("Jami: 108 000 so'm • 12 dona"), findsOneWidget);

      await tester.tap(find.byKey(const Key('delivery-confirm')));
      await tester.pumpAndSettle();
      expect(c.outbox, hasLength(1));
      expect(c.outbox.single.eventType, 'stock_intake');
      expect(c.outbox.single.payload['supplier_name'], 'Ali Opa');
      expect(c.outbox.single.payload['total_base_qty'], 12);
      expect(c.products.first.stockQty, 36);
      expect(find.text('open'), findsOneWidget, reason: 'screen closed');
      expect(tester.takeException(), isNull);
    });
  });

  group('continuous scan', () {
    test('ScanDebouncer ignores the same code inside the cooldown', () {
      final d = ScanDebouncer();
      final t = DateTime.utc(2026, 12, 26, 10);
      expect(d.accept('A', t), isTrue);
      expect(d.accept('A', t.add(const Duration(milliseconds: 400))), isFalse);
      expect(d.accept('B', t.add(const Duration(milliseconds: 500))), isTrue);
      expect(d.accept('A', t.add(const Duration(milliseconds: 900))), isTrue);
      expect(d.accept('A', t.add(const Duration(milliseconds: 2500))), isTrue);
    });

    testWidgets('the camera screen stays open, shows the strip, undo works', (
      tester,
    ) async {
      // No camera in tests: the USB / manual-entry layout is used.
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      try {
        _phone(tester);
        final seen = <String>[];
        var undone = 0;
        await tester.pumpWidget(
          MaterialApp(
            home: BarcodeScannerScreen(
              onScan: (code) {
                seen.add(code);
                return ScanFeedback('Qo\'shildi $code', onUndo: () => undone++);
              },
            ),
          ),
        );
        await tester.enterText(find.byType(TextField), '4780012345678');
        await tester.tap(find.text('TOPISH'));
        await tester.pump(const Duration(milliseconds: 300));
        expect(seen, ['4780012345678']);
        expect(find.text("Qo'shildi 4780012345678"), findsOneWidget);
        expect(find.text('TAYYOR (1)'), findsOneWidget);

        // The same code again right away is the same bottle: ignored.
        await tester.enterText(find.byType(TextField), '4780012345678');
        await tester.tap(find.text('TOPISH'));
        await tester.pump(const Duration(milliseconds: 300));
        expect(seen, hasLength(1));

        await tester.enterText(find.byType(TextField), '4780012345679');
        await tester.tap(find.text('TOPISH'));
        await tester.pump(const Duration(milliseconds: 300));
        expect(seen, hasLength(2));
        expect(find.text('TAYYOR (2)'), findsOneWidget);

        await tester.tap(find.byKey(const Key('scan-undo')));
        await tester.pump(const Duration(milliseconds: 300));
        expect(undone, 1);
        expect(find.text('TAYYOR (1)'), findsOneWidget);
        expect(find.byKey(const Key('scan-feedback')), findsNothing);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });
  });

  group('stocktake', () {
    test('undoStocktakeAdd takes the scan back', () async {
      final c = await _seeded();
      await c.startStocktake();
      final p = c.products[0];
      await c.addStocktakeCount(product: p, packs: 0, units: 1);
      await c.undoStocktakeAdd(
        productId: p.id,
        addedUnits: 1,
        removeIfEmpty: true,
      );
      expect(c.stocktake!.itemFor(p.id), isNull);

      await c.addStocktakeCount(product: p, packs: 0, units: 2);
      await c.addStocktakeCount(product: p, packs: 0, units: 1);
      await c.undoStocktakeAdd(productId: p.id, addedUnits: 1);
      expect(c.stocktake!.itemFor(p.id)!.countedQty, 2);

      // A DataMatrix code is free to be scanned again after the undo.
      await c.addStocktakeCount(
        product: p,
        packs: 0,
        units: 1,
        markingKey: 'k1',
      );
      expect(c.stocktake!.hasMarking('k1'), isTrue);
      await c.undoStocktakeAdd(
        productId: p.id,
        addedUnits: 1,
        markingKey: 'k1',
      );
      expect(c.stocktake!.hasMarking('k1'), isFalse);
      expect(c.stocktake!.itemFor(p.id)!.countedQty, 2);
    });
  });

  group('quick price', () {
    test('updateProductPrices changes prices only, through product_upsert',
        () async {
      final c = await _seeded();
      final saved = await c.updateProductPrices(
        c.products[0],
        salePrice: 13000,
        packSalePrice: 80000,
      );
      expect(saved.salePrice, 13000);
      expect(saved.packSalePrice, 80000);
      expect(saved.stockQty, 24, reason: 'stock untouched');
      expect(c.outbox, hasLength(1), reason: 'no stock_adjust');
      expect(c.outbox.single.eventType, 'product_upsert');
      expect(c.outbox.single.payload.containsKey('stock_qty'), isFalse);
      expect(c.outbox.single.payload['sale_price'], 13000);

      await expectLater(
        c.updateProductPrices(c.products[0], salePrice: 8000),
        throwsException,
      );
      expect(c.outbox, hasLength(1));
    });

    test('quickPriceError mirrors the product form rules', () {
      final p = _product('p1');
      expect(quickPriceError(p, 12000, 0), isNull);
      expect(quickPriceError(p, 0, 0), isNotNull);
      expect(quickPriceError(p, 8000, 0), contains('kelish narxidan kam'));
      expect(quickPriceError(p, 12000, 50000), contains('Blok sotuv narxi'));
      expect(quickPriceError(p, 12000, 54000), isNull);
    });

    testWidgets('sheet shows the live margin and blocks a loss', (
      tester,
    ) async {
      _phone(tester);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: QuickPriceSheet(product: _product('p1'))),
        ),
      );
      expect(find.text('Ustama: +33,3%'), findsOneWidget);
      await tester.enterText(find.byKey(const Key('price-sale')), '8000');
      await tester.pump();
      expect(find.text('Ustama: -11,1%'), findsOneWidget);
      await tester.tap(find.byKey(const Key('price-save')));
      await tester.pump();
      expect(find.byKey(const Key('price-error')), findsOneWidget);
    });
  });

  group('Bugun dashboard', () {
    // 2026-12-26 15:00 in Tashkent.
    final now = DateTime.utc(2026, 12, 26, 10);

    test('aggregates only the shifts of today', () {
      final shifts = [
        // closed this morning (Tashkent 10:00)
        _shift(
          id: 'a',
          opened: '2026-12-26T02:00:00Z',
          closed: '2026-12-26T05:00:00Z',
          cash: 1000000,
          card: 500000,
          count: 10,
          profit: 100000,
        ),
        // closed yesterday: not today
        _shift(
          id: 'b',
          opened: '2026-12-25T02:00:00Z',
          closed: '2026-12-25T10:00:00Z',
          cash: 9000000,
          count: 99,
          profit: 900000,
        ),
        // still open
        _shift(
          id: 'c',
          status: 'open',
          handover: 'none',
          opened: '2026-12-26T03:00:00Z',
          cash: 200000,
          count: 3,
          profit: 20000,
          expected: 450000,
        ),
        // closed 01:00 Tashkent time on the 26th (20:00 UTC on the 25th)
        _shift(
          id: 'd',
          opened: '2026-12-25T12:00:00Z',
          closed: '2026-12-25T20:00:00Z',
          cash: 300000,
          debt: 100000,
          count: 2,
          profit: 30000,
        ),
      ];
      final t = computeToday(shifts, now);
      expect(t.sales, 1500000 + 200000 + 400000);
      expect(t.salesCount, 15);
      expect(t.profit, 150000);
      expect(t.openShifts, 1);
      expect(t.cashInDrawers, 450000);
      expect(t.shiftCount, 3);
      expect(computeToday(const [], now).sales, 0);
    });

    test('alerts: only non-zero, rejected sync events first', () {
      final a = buildTodayAlerts(
        low: 2,
        out: 0,
        expiring: 1,
        pendingHandover: 3,
        forgottenShifts: 0,
        rejectedSync: 1,
      );
      expect(a.map((e) => e.kind), [
        TodayAlertKind.rejectedSync,
        TodayAlertKind.pendingHandover,
        TodayAlertKind.low,
        TodayAlertKind.expiring,
      ]);
      expect(a.map((e) => e.count), [1, 3, 2, 1]);
      expect(
        buildTodayAlerts(
          low: 0,
          out: 0,
          expiring: 0,
          pendingHandover: 0,
          forgottenShifts: 0,
          rejectedSync: 0,
        ),
        isEmpty,
      );
    });

    test('handover: a big difference needs the extra tap', () {
      expect(needsExtraConfirm(3450000, 3454000), isFalse);
      expect(needsExtraConfirm(3000000, 3454000), isTrue);
      expect(needsExtraConfirm(3464000, 3454000), isFalse);
      expect(needsExtraConfirm(3464001, 3454000), isTrue);
    });

    testWidgets('screen shows the figures and every chip jumps', (tester) async {
      final c = await _seeded();
      c.products = [
        _product('p1', stock: 3), // low (3 <= 6)
        _product('p2', stock: 0), // out
        _product('p3', stock: 100),
      ];
      c.failedEvents = [
        const FailedSyncEvent(
          id: 'e1',
          eventType: 'stock_intake',
          entityId: 'x',
          failedAt: '2026-12-26T01:00:00Z',
        ),
      ];
      final source = _FakeShifts([
        _shift(
          id: 'a',
          opened: '2026-12-26T02:00:00Z',
          closed: '2026-12-26T05:00:00Z',
          cash: 1000000,
          card: 500000,
          count: 10,
          profit: 100000,
        ),
        _shift(
          id: 'c',
          status: 'open',
          handover: 'none',
          opened: '2026-12-26T03:00:00Z',
          cash: 200000,
          count: 3,
          profit: 20000,
          expected: 450000,
        ),
      ], pending: 2);
      final jumps = <TodayAlertKind>[];
      _phone(tester);
      await tester.pumpWidget(
        MaterialApp(
          theme: BariBizTheme.light(),
          home: TodayScreen(
            controller: c,
            source: source,
            clock: () => now,
            onJump: jumps.add,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text("1 700 000 so'm"), findsOneWidget);
      expect(find.text('13 ta chek'), findsOneWidget);
      expect(find.text('+120 000 so\'m'), findsOneWidget);
      expect(find.text("1 ta • 450 000 so'm"), findsOneWidget);

      for (final k in [
        TodayAlertKind.low,
        TodayAlertKind.out,
        TodayAlertKind.pendingHandover,
        TodayAlertKind.rejectedSync,
      ]) {
        expect(find.byKey(Key('today-alert-${k.name}')), findsOneWidget);
        await tester.tap(find.byKey(Key('today-alert-${k.name}')));
      }
      expect(jumps, [
        TodayAlertKind.low,
        TodayAlertKind.out,
        TodayAlertKind.pendingHandover,
        TodayAlertKind.rejectedSync,
      ]);
      expect(find.byKey(const Key('today-alert-expiring')), findsNothing);

      // The red banner jumps to the rejected events as well.
      await tester.tap(find.byKey(const Key('failed-events-banner')));
      expect(jumps.last, TodayAlertKind.rejectedSync);
    });

    testWidgets('quiet day: no chips, all-ok note', (tester) async {
      final c = await _seeded();
      c.products = [_product('p3', stock: 100)];
      _phone(tester);
      await tester.pumpWidget(
        MaterialApp(
          theme: BariBizTheme.light(),
          home: TodayScreen(
            controller: c,
            source: _FakeShifts(const []),
            clock: () => now,
            onJump: (_) {},
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        tester.widget<Text>(find.byKey(const Key('today-sales'))).data,
        "0 so'm",
      );
      expect(find.byKey(const Key('today-all-ok')), findsOneWidget);
    });

    testWidgets('shell: Bugun is the first tab and a chip opens the list', (
      tester,
    ) async {
      final c = await _seeded(client: _quietServer());
      c.products = [
        _product('p1', stock: 3),
        _product('p2', stock: 100),
      ];
      _phone(tester);
      await tester.pumpWidget(
        MaterialApp(theme: BariBizTheme.light(), home: AppShell(controller: c)),
      );
      await tester.pumpAndSettle();
      expect(find.text('BUGUN SAVDO'), findsOneWidget);

      await tester.tap(find.byKey(const Key('today-alert-low')));
      await tester.pumpAndSettle();
      expect(find.text('Tovar p1'), findsOneWidget);
      expect(find.text('Tovar p2'), findsNothing, reason: 'Kam filter');
    });

    testWidgets('shell: a rejected event shows the banner and leads to POS Ulash',
        (tester) async {
      final c = await _seeded(client: _quietServer());
      c.failedEvents = [
        const FailedSyncEvent(
          id: 'e1',
          eventType: 'stock_intake',
          entityId: 'x',
          failedAt: '2026-12-26T01:00:00Z',
        ),
      ];
      _phone(tester);
      await tester.pumpWidget(
        MaterialApp(theme: BariBizTheme.light(), home: AppShell(controller: c)),
      );
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('failed-events-banner')), findsOneWidget);
      await tester.tap(find.byKey(const Key('failed-events-banner')));
      await tester.pumpAndSettle();
      expect(find.text('QR ULASH'), findsOneWidget);
    });
  });

  group('inline shift accept', () {
    Future<void> open(WidgetTester tester, _FakeShifts f, ShiftView s) async {
      _phone(tester);
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (context) => TextButton(
              onPressed: () => showShiftAcceptPad(context, f, s),
              child: const Text('open'),
            ),
          ),
        ),
      );
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();
    }

    Future<void> type(WidgetTester tester, String digits) async {
      for (final d in digits.split('')) {
        await tester.tap(find.byKey(Key('pad-$d')));
      }
      await tester.pump();
    }

    testWidgets('number pad, one confirm, no second dialog', (tester) async {
      final f = _FakeShifts(const []);
      final s = _shift(expected: 3454000, actual: 3454000);
      await open(tester, f, s);
      // Blind recount: the cashier's count is not shown and the field starts empty.
      expect(find.byKey(const Key('pad-display')), findsOneWidget);
      expect(find.textContaining('3 454 000'), findsNothing);

      await type(tester, '3450000');
      expect(find.text("3 450 000 so'm"), findsOneWidget);
      await tester.tap(find.byKey(const Key('pad-confirm')));
      await tester.pumpAndSettle();
      expect(f.accepted, {'s1': 3450000});
      expect(find.byKey(const Key('pad-display')), findsNothing);
    });

    testWidgets('a big difference asks for one more tap', (tester) async {
      final f = _FakeShifts(const []);
      final s = _shift(expected: 3454000, actual: 3454000);
      await open(tester, f, s);
      await type(tester, '3000000');
      await tester.tap(find.byKey(const Key('pad-confirm')));
      await tester.pump();
      expect(f.accepted, isEmpty);
      expect(find.byKey(const Key('pad-warning')), findsOneWidget);
      expect(find.text('BARIBIR QABUL QILISH'), findsOneWidget);

      await tester.tap(find.byKey(const Key('pad-confirm')));
      await tester.pumpAndSettle();
      expect(f.accepted, {'s1': 3000000});
    });

    testWidgets('editing the amount clears the warning; empty is refused;'
        ' zero is allowed', (tester) async {
      final f = _FakeShifts(const []);
      final s = _shift(expected: 100000, actual: 100000);
      await open(tester, f, s);
      await tester.tap(find.byKey(const Key('pad-confirm')));
      await tester.pump();
      expect(find.byKey(const Key('pad-error')), findsOneWidget);
      expect(f.accepted, isEmpty);

      await type(tester, '5');
      await tester.tap(find.byKey(const Key('pad-confirm')));
      await tester.pump();
      expect(find.byKey(const Key('pad-warning')), findsOneWidget);
      await tester.tap(find.byKey(const Key('pad-back')));
      await tester.pump();
      expect(find.byKey(const Key('pad-warning')), findsNothing);

      await type(tester, '0');
      expect(find.text("0 so'm"), findsOneWidget);
      await type(tester, '00');
      expect(find.text("0 so'm"), findsOneWidget, reason: 'no leading zeros');
    });
  });
}
