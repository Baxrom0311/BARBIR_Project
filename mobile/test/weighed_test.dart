import 'dart:convert';

import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/utils/formatters.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

Product _weighed({int stock = 12500, int cost = 40000, int sale = 55000}) =>
    Product(
      id: 'w1',
      name: 'Olma',
      barcode: '2000001',
      category: 'Meva',
      packQty: 1,
      stockQty: stock,
      minStockQty: 2000,
      costPrice: cost,
      salePrice: sale,
      isMarked: false,
      isActive: true,
      createdAt: '2026-12-01T00:00:00Z',
      updatedAt: '2026-12-01T00:00:00Z',
      sku: 'OLMA-1',
      isWeighed: true,
    );

Future<AppController> _ctrl() async {
  SharedPreferences.setMockInitialValues({});
  FlutterSecureStorage.setMockInitialValues({});
  final c = AppController();
  await c.init(skipAuthForTest: true);
  c.products = [_weighed()];
  return c;
}

void main() {
  group('kg parsing and formatting', () {
    test('valid inputs', () {
      expect(parseKgToGrams('0'), 0);
      expect(parseKgToGrams('1'), 1000);
      expect(parseKgToGrams('1,5'), 1500);
      expect(parseKgToGrams('1.5'), 1500);
      expect(parseKgToGrams('12.345'), 12345);
      expect(parseKgToGrams('0,001'), 1);
      expect(parseKgToGrams(' 2, '), 2000);
      expect(parseKgToGrams('999999999,999'), 999999999999);
    });

    test('rejects invalid', () {
      for (final s in [
        '1,2345',
        '-1',
        '-0,5',
        '',
        ',',
        'abc',
        '1,2,3',
        '1e3',
        '1234567890',
      ]) {
        expect(parseKgToGrams(s), isNull, reason: s);
      }
    });

    test('format and round trip', () {
      expect(formatKg(0), '0 kg');
      expect(formatKg(1000), '1 kg');
      expect(formatKg(1500), '1,5 kg');
      expect(formatKg(12345), '12,345 kg');
      expect(formatKg(1), '0,001 kg');
      expect(formatSignedKg(-250), '-0,25 kg');
      expect(formatSignedKg(500), '+0,5 kg');
      for (final g in [0, 1, 10, 999, 1000, 1500, 12345, 999999999999]) {
        expect(parseKgToGrams(formatKgNumber(g)), g);
      }
    });

    test('line value rounds half away from zero', () {
      expect(weighedValueUzs(55000, 1500), 82500);
      expect(weighedValueUzs(1, 500), 1);
      expect(weighedValueUzs(1, 499), 0);
      expect(weighedValueUzs(1, -500), -1);
    });
  });

  group('weighed stocktake', () {
    test('diff math in grams and integer payload', () async {
      final c = await _ctrl();
      await c.startStocktake();
      final p = c.products.first;
      await c.addStocktakeCount(
        product: p,
        packs: 0,
        units: parseKgToGrams('12,345')!,
      );
      final item = c.stocktake!.itemFor('w1')!;
      expect(item.isWeighed, isTrue);
      expect(item.expectedQty, 12500);
      expect(item.countedQty, 12345);
      expect(item.diffQty, -155);
      // 40000 so'm/kg * -155 g / 1000 = -6200
      expect(item.diffValueUzs, -6200);

      await c.addStocktakeCount(product: p, packs: 0, units: 655);
      expect(c.stocktake!.itemFor('w1')!.countedQty, 13000);

      final payload = c.stocktake!.toAuditPayload(
        title: 't',
        auditorName: 'a',
        totalProducts: 1,
        createdAt: 'x',
      );
      final decoded = jsonDecode(jsonEncode(payload)) as Map<String, dynamic>;
      final it = (decoded['items'] as List).single as Map<String, dynamic>;
      expect(it['counted_qty'], isA<int>());
      expect(it['counted_qty'], 13000);
      expect(it['expected_qty'], 12500);
      expect(it['diff_qty'], 500);
      expect(it['diff_value_uzs'], 20000);
      expect(it.containsKey('is_weighed'), isFalse);

      await c.finishStocktake();
      expect(c.products.first.stockQty, 13000);
    });

    test('draft json round trip keeps weighed flag', () async {
      final c = await _ctrl();
      await c.startStocktake();
      await c.addStocktakeCount(
        product: c.products.first,
        packs: 0,
        units: 100,
      );
      final back =
          jsonDecode(jsonEncode(c.stocktake!.toJson())) as Map<String, dynamic>;
      expect((back['items'] as List).single['is_weighed'], true);
    });
  });

  group('weighed product', () {
    test('labels', () {
      final p = _weighed();
      expect(p.stockLabel, '12,5 kg');
      expect(p.priceUnit, "so'm/kg");
      expect(p.valueOf(1500, 55000), 82500);
    });

    test(
      'metadata edit keeps stock, sku and is_weighed and sends no stock_qty',
      () async {
        final c = await _ctrl();
        await c.upsertProduct(
          id: 'w1',
          name: 'Olma qizil',
          barcode: '2000001',
          category: 'Meva',
          packQty: 1,
          stockQty: 0, // stale form value must be ignored
          minStockQty: 3000,
          costPrice: 40000,
          salePrice: 56000,
          isMarked: false,
        );
        final p = c.products.first;
        expect(p.stockQty, 12500);
        expect(p.sku, 'OLMA-1');
        expect(p.isWeighed, isTrue);
        final payload = c.outbox.last.payload;
        expect(payload.containsKey('stock_qty'), isFalse);
        expect(payload['is_weighed'], true);
        expect(payload['sku'], 'OLMA-1');
      },
    );

    test('writeoff and intake use grams and per-kg value', () async {
      final c = await _ctrl();
      await c.recordWriteoff(
        product: c.products.first,
        qtyBase: 500,
        reason: 'x',
      );
      expect(c.products.first.stockQty, 12000);
      expect(c.outbox.last.payload['qty_base'], 500);
      expect(c.outbox.last.payload['total_loss'], 20000);

      await c.recordQuickIntake(
        product: c.products.first,
        supplierName: 's',
        packsQty: 0,
        unitsQty: 2500,
        enteredAsPackCost: false,
        enteredPrice: 42000,
        paidUzs: 0,
      );
      final pl = c.outbox.last.payload;
      expect(pl['total_base_qty'], 2500);
      expect(pl['total_cost'], 105000);
      expect(pl['unit_cost'], 42000);
      expect(c.products.first.stockQty, 14500);
    });
  });
}
