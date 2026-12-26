import 'package:baribiz_mobile/core/services/shifts_api.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/utils/formatters.dart';
import 'package:baribiz_mobile/core/utils/intake_math.dart';
import 'package:baribiz_mobile/features/shifts/shifts_format.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/stocktake.dart';
import 'package:baribiz_mobile/models/warehouse_movement.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

Map<String, dynamic> _json(Map<String, dynamic> extra) => {
  'id': 'p1',
  'name': 'Sut',
  'barcode': '4780001',
  'pack_qty': 1,
  'stock_qty': 3200,
  'min_stock_qty': 1000,
  'sale_price': 12000,
  'cost_price': 9000,
  ...extra,
};

Product _p(Map<String, dynamic> extra) => Product.fromJson(_json(extra));

final _today = DateTime(2026, 12, 20);

void main() {
  group('unit normalisation', () {
    test('absent means dona, weighed means kg, measured units are kept', () {
      expect(normalizeUnit(null), 'dona');
      expect(normalizeUnit(''), 'dona');
      expect(normalizeUnit('xyz'), 'dona');
      expect(normalizeUnit(null, isWeighed: true), 'kg');
      expect(normalizeUnit('dona', isWeighed: true), 'kg');
      expect(normalizeUnit(' Litr '), 'litr');
      expect(normalizeUnit('metr'), 'metr');
      expect(isMeasuredUnit('litr'), isTrue);
      expect(isMeasuredUnit('dona'), isFalse);
      expect(isMeasuredUnit(null), isFalse);
    });

    test('unitTitle', () {
      expect([for (final u in kProductUnits) unitTitle(u)], [
        'Dona',
        'Kg',
        'Litr',
        'Metr',
      ]);
    });
  });

  group('measured quantity formatting and parsing', () {
    test('format with each unit', () {
      expect(formatMeasured(12500, 'kg'), '12,5 kg');
      expect(formatMeasured(3200, 'litr'), '3,2 litr');
      expect(formatMeasured(7500, 'metr'), '7,5 metr');
      expect(formatMeasured(1000), '1 kg');
      expect(formatMeasured(1, 'litr'), '0,001 litr');
      expect(formatSignedMeasured(500, 'litr'), '+0,5 litr');
      expect(formatSignedMeasured(-1250, 'metr'), '-1,25 metr');
      expect(formatSignedMeasured(0, 'kg'), '0 kg');
    });

    test('parse decimals to thousandths and round trip', () {
      expect(parseMeasured('3,2'), 3200);
      expect(parseMeasured('7.5'), 7500);
      expect(parseMeasured('12'), 12000);
      expect(parseMeasured('0,001'), 1);
      expect(parseMeasured('1,2345'), isNull);
      expect(parseMeasured('-1'), isNull);
      expect(parseMeasured(''), isNull);
      for (final v in [0, 1, 999, 1000, 3200, 12500]) {
        expect(parseMeasured(formatKgNumber(v)), v);
      }
    });

    test('limit message names the unit', () {
      expect(weighedLimitMessage('kg'), kWeighedLimitMessage);
      expect(weighedLimitMessage('litr'), contains('litr'));
    });
  });

  group('Product unit', () {
    test('old server without unit: dona, or kg when weighed', () {
      final d = _p({});
      expect(d.unit, 'dona');
      expect(d.isWeighed, isFalse);
      expect(d.expiryDate, isNull);
      expect(d.expiryDays, isNull);
      expect(d.expiryLabel(now: _today), isNull);
      final w = _p({'is_weighed': true});
      expect(w.unit, 'kg');
      expect(w.isWeighed, isTrue);
    });

    test('litr and metr keep is_weighed and show unit everywhere', () {
      final l = _p({'unit': 'litr'});
      expect(l.unit, 'litr');
      expect(l.isWeighed, isTrue);
      expect(l.stockLabel, '3,2 litr');
      expect(l.stockDetailLabel, '3,2 litr');
      expect(l.priceUnit, "so'm/litr");
      expect(l.formatQty(500), '0,5 litr');
      final m = _p({'unit': 'metr', 'is_weighed': true});
      expect(m.priceUnit, "so'm/metr");
      expect(m.valueOf(7500, 10000), 75000);
    });

    test('dona keeps Blok + Dona math', () {
      final d = _p({'pack_qty': 6, 'stock_qty': 38, 'unit': 'dona'});
      expect(d.stockLabel, '6 blok + 2 dona');
      expect(d.stockDetailLabel, '6 blok + 2 dona (38 dona)');
      expect(d.priceUnit, "so'm");
      expect(d.formatQty(38), '38 dona');
    });

    test('json round trip keeps unit and expiry, copyWith keeps unit', () {
      final p = _p({
        'unit': 'litr',
        'expiry_date': '2027-01-05',
        'expiry_days': 16,
      });
      final j = p.toJson();
      expect(j['unit'], 'litr');
      expect(j['is_weighed'], true);
      final back = Product.fromJson(j);
      expect(back.unit, 'litr');
      expect(back.expiryDate, '2027-01-05');
      expect(back.copyWith(stockQty: 1).unit, 'litr');
      expect(_p({}).toJson()['unit'], 'dona');
    });
  });

  group('expiry', () {
    test('days from date, from expiry_days, and labels', () {
      final soon = _p({'expiry_date': '2026-12-25'});
      expect(soon.daysToExpiry(_today), 5);
      expect(soon.expiryLabel(now: _today), 'Muddati: 5 kun');
      expect(soon.isExpiringSoon(now: _today), isTrue);

      final today = _p({'expiry_date': '2026-12-20'});
      expect(today.expiryLabel(now: _today), 'Muddati: bugun');

      final expired = _p({'expiry_date': '2026-12-01'});
      expect(expired.daysToExpiry(_today), -19);
      expect(expired.expiryLabel(now: _today), "Muddati o'tgan");
      expect(expired.isExpiringSoon(now: _today), isTrue);

      final far = _p({'expiry_date': '2027-06-01'});
      expect(far.isExpiringSoon(now: _today), isFalse);
      expect(far.expiryLabel(now: _today), isNull);

      final edge = _p({'expiry_date': '2027-01-19'});
      expect(edge.daysToExpiry(_today), 30);
      expect(edge.isExpiringSoon(now: _today), isTrue);
      expect(_p({'expiry_date': '2027-01-20'}).isExpiringSoon(now: _today), isFalse);

      // Only expiry_days from the server.
      expect(_p({'expiry_days': 7}).isExpiringSoon(now: _today), isTrue);
      expect(_p({'expiry_days': 70}).isExpiringSoon(now: _today), isFalse);
      expect(_p({}).isExpiringSoon(now: _today), isFalse);
    });

    test('expiringProducts filters and sorts soonest first', () {
      final a = _p({'id': 'a', 'expiry_date': '2027-01-10'});
      final b = _p({'id': 'b', 'expiry_date': '2026-12-01'});
      final c = _p({'id': 'c', 'expiry_date': '2027-09-01'});
      final d = _p({'id': 'd'});
      final e = _p({'id': 'e', 'expiry_date': '2026-12-22', 'is_active': false});
      final out = expiringProducts([a, b, c, d, e], now: _today);
      expect([for (final p in out) p.id], ['b', 'a']);
    });

    test('parseExpiryDate and daysUntilDate', () {
      expect(parseExpiryDate('2027-03-15'), '2027-03-15');
      expect(parseExpiryDate(' 2027-03-15 '), '2027-03-15');
      expect(parseExpiryDate('2027-02-31'), isNull);
      expect(parseExpiryDate('15.03.2027'), isNull);
      expect(parseExpiryDate(''), isNull);
      expect(daysUntilDate('2026-12-21', _today), 1);
      expect(daysUntilDate('2026-12-21T10:00:00Z', _today), 1);
      expect(daysUntilDate(null, _today), isNull);
      expect(daysUntilDate('bad', _today), isNull);
    });

    test('intake payload carries expiry_date only when given', () {
      final product = _p({'unit': 'litr'});
      final calc = calcIntake(
        product: product,
        packsQty: 0,
        unitsQty: 2500,
        enteredAsPackCost: false,
        enteredPrice: 9000,
        paidUzs: 0,
      );
      Map<String, dynamic> build(String? expiry) => buildIntakePayload(
        intakeId: 'in1',
        product: product,
        supplierName: '',
        packsQty: 0,
        unitsQty: 2500,
        calc: calc,
        paidUzs: 0,
        notes: '',
        createdBy: 'x',
        createdAt: '2026-12-20T00:00:00Z',
        expiryDate: expiry,
      );
      expect(build('2027-01-05')['expiry_date'], '2027-01-05');
      expect(build(null).containsKey('expiry_date'), isFalse);
      expect(build('').containsKey('expiry_date'), isFalse);
      expect(build(null)['total_base_qty'], 2500);
      expect(build(null)['total_cost'], 22500);
    });
  });

  group('controller', () {
    Future<AppController> ctrl() async {
      SharedPreferences.setMockInitialValues({});
      FlutterSecureStorage.setMockInitialValues({});
      final c = AppController();
      await c.init(skipAuthForTest: true);
      return c;
    }

    test('new litr product is sent with unit and no pack data', () async {
      final c = await ctrl();
      final p = await c.upsertProduct(
        name: 'Sut',
        barcode: '4780009',
        category: 'Sut',
        packQty: 6,
        stockQty: 50,
        minStockQty: 1000,
        costPrice: 9000,
        salePrice: 12000,
        isMarked: false,
        unit: 'litr',
      );
      expect(p.unit, 'litr');
      expect(p.isWeighed, isTrue);
      expect(p.packQty, 1);
      expect(p.stockQty, 0);
      final payload = c.outbox.first.payload;
      expect(payload['unit'], 'litr');
      expect(payload['is_weighed'], true);
      expect(payload['stock_qty'], 0);
      expect(payload.containsKey('expiry_date'), isFalse);
    });

    test('unit of a product with stock cannot change, empty one can', () async {
      final c = await ctrl();
      final p = await c.upsertProduct(
        name: 'Suv',
        barcode: '4780010',
        category: 'Suv',
        packQty: 1,
        stockQty: 5,
        minStockQty: 1,
        costPrice: 1000,
        salePrice: 2000,
        isMarked: false,
      );
      expect(p.unit, 'dona');
      await expectLater(
        c.upsertProduct(
          id: p.id,
          name: 'Suv',
          barcode: '4780010',
          category: 'Suv',
          packQty: 1,
          stockQty: 5,
          minStockQty: 1,
          costPrice: 1000,
          salePrice: 2000,
          isMarked: false,
          unit: 'litr',
        ),
        throwsException,
      );
      final q = await c.upsertProduct(
        name: 'Bo\'sh',
        barcode: '4780011',
        category: 'Suv',
        packQty: 1,
        stockQty: 0,
        minStockQty: 1,
        costPrice: 1000,
        salePrice: 2000,
        isMarked: false,
      );
      final changed = await c.upsertProduct(
        id: q.id,
        name: 'Bo\'sh',
        barcode: '4780011',
        category: 'Suv',
        packQty: 1,
        stockQty: 0,
        minStockQty: 1,
        costPrice: 1000,
        salePrice: 2000,
        isMarked: false,
        unit: 'metr',
      );
      expect(changed.unit, 'metr');
      expect(changed.isWeighed, isTrue);
    });

    test('intake with expiry sets product expiry and event field', () async {
      final c = await ctrl();
      final p = await c.upsertProduct(
        name: 'Sut',
        barcode: '4780012',
        category: 'Sut',
        packQty: 1,
        stockQty: 0,
        minStockQty: 1000,
        costPrice: 9000,
        salePrice: 12000,
        isMarked: false,
        unit: 'litr',
      );
      await c.recordQuickIntake(
        product: p,
        supplierName: '',
        packsQty: 0,
        unitsQty: 2500,
        enteredAsPackCost: false,
        enteredPrice: 9000,
        paidUzs: 22500,
        expiryDate: '2027-01-05',
      );
      final ev = c.outbox.firstWhere((e) => e.eventType == 'stock_intake');
      expect(ev.payload['expiry_date'], '2027-01-05');
      final updated = c.products.firstWhere((x) => x.id == p.id);
      expect(updated.stockQty, 2500);
      expect(updated.expiryDate, '2027-01-05');
      expect(updated.unit, 'litr');
      expect(c.movements.first.unit, 'litr');

      await c.recordQuickIntake(
        product: updated,
        supplierName: '',
        packsQty: 0,
        unitsQty: 1000,
        enteredAsPackCost: false,
        enteredPrice: 9000,
        paidUzs: 9000,
        expiryDate: 'garbage',
      );
      final ev2 = c.outbox.lastWhere((e) => e.eventType == 'stock_intake');
      expect(ev2.payload.containsKey('expiry_date'), isFalse);
    });
  });

  group('stocktake and movement units', () {
    test('stocktake item keeps litr through json, kg stays implicit', () {
      const litr = StocktakeItem(
        productId: 'p',
        productName: 'Sut',
        barcode: '1',
        packQty: 1,
        expectedQty: 3000,
        countedQty: 2500,
        unitCost: 10000,
        isWeighed: true,
        unit: 'litr',
      );
      final j = litr.toJson();
      expect(j['unit'], 'litr');
      expect(StocktakeItem.fromJson(j).unit, 'litr');
      expect(litr.diffValueUzs, -5000);
      expect(litr.copyWith(countedQty: 3000).unit, 'litr');
      final kg = StocktakeItem.fromJson({'is_weighed': true});
      expect(kg.unit, 'kg');
      expect(kg.toJson().containsKey('unit'), isFalse);
    });

    test('movement unit json', () {
      final m = WarehouseMovement.fromJson({
        'id': 'm',
        'qty_delta': 1500,
        'is_weighed': true,
        'unit': 'metr',
      });
      expect(m.unit, 'metr');
      expect(m.toJson()['unit'], 'metr');
      expect(WarehouseMovement.fromJson({'id': 'x'}).isWeighed, isFalse);
      expect(
        WarehouseMovement.fromJson({'id': 'y', 'is_weighed': true}).unit,
        'kg',
      );
    });
  });

  group('shifts', () {
    test('kassa label and cash_diff_reason, old server tolerated', () {
      expect(kassaLabel(2), 'Kassa 2');
      expect(kassaLabel(0), 'Kassa');
      final s = ShiftView.fromJson({
        'id': 's1',
        'kassa_no': 3,
        'cash_diff_reason': ' Qaytim berilmadi ',
      });
      expect(s.kassaNo, 3);
      expect(s.cashDiffReason, 'Qaytim berilmadi');
      final old = ShiftView.fromJson({'id': 's2'});
      expect(old.cashDiffReason, '');
      expect(old.kassaNo, 0);
    });
  });
}
