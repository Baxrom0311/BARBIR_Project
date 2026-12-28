import 'dart:convert';

import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/models/business_modules.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

Map<String, dynamic> _shirtJson() => {
  'id': 'p-shirt',
  'name': 'Futbolka',
  'barcode': '4780000000017',
  'category': 'Kiyim',
  'pack_qty': 1,
  'stock_qty': 9,
  'cost_price': 60000,
  'sale_price': 100000,
  'is_active': true,
  'variants': [
    {
      'id': 'v1',
      'product_id': 'p-shirt',
      'size': 'M',
      'color': 'Qora',
      'sku': '',
      'barcode': '2000000012345',
      'sale_price': null,
      'stock_qty': 5,
      'is_active': true,
      'updated_at': '2026-12-20T10:00:00Z',
    },
    {
      'id': 'v2',
      'product_id': 'p-shirt',
      'size': 'L',
      'color': '',
      'barcode': '2000000012346',
      'sale_price': '120000',
      'stock_qty': '4.0',
      'is_active': 1,
    },
    {
      'id': 'v3',
      'size': '',
      'color': 'Qizil',
      'barcode': '2000000012347',
      'sale_price': 95000.0,
      'stock_qty': 0,
      'is_active': false,
    },
  ],
};

Product _product(String id, String barcode, {String? packBarcode}) => Product(
  id: id,
  name: 'Tovar $id',
  barcode: barcode,
  packBarcode: packBarcode,
  category: 'Kiyim',
  packQty: 6,
  stockQty: 10,
  minStockQty: 2,
  costPrice: 1000,
  salePrice: 2000,
  isMarked: false,
  isActive: true,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
);

void main() {
  group('ProductVariant parsing', () {
    test('a product with variants: null vs own price, string numbers, inactive kept', () {
      final p = Product.fromJson(_shirtJson());
      expect(p.variants, hasLength(3));

      final m = p.variants[0];
      expect(m.id, 'v1');
      expect(m.productId, 'p-shirt');
      expect(m.salePrice, isNull);
      expect(m.effectivePrice(p.salePrice), 100000);
      expect(m.stockQty, 5);
      expect(m.isActive, isTrue);

      final l = p.variants[1];
      expect(l.salePrice, 120000);
      expect(l.effectivePrice(p.salePrice), 120000);
      expect(l.stockQty, 4);
      expect(l.isActive, isTrue);
      expect(l.sku, '');
      expect(l.updatedAt, '');

      final red = p.variants[2];
      // Missing product_id falls back to the parent product.
      expect(red.productId, 'p-shirt');
      expect(red.salePrice, 95000);
      expect(red.isActive, isFalse);

      expect(p.activeVariants.map((v) => v.id), ['v1', 'v2']);
    });

    test('absent, null, empty or malformed variants mean none', () {
      final base = Map<String, dynamic>.from(_shirtJson())..remove('variants');
      expect(Product.fromJson(base).variants, isEmpty);
      expect(Product.fromJson({...base, 'variants': null}).variants, isEmpty);
      expect(Product.fromJson({...base, 'variants': []}).variants, isEmpty);
      expect(Product.fromJson({...base, 'variants': 'x'}).variants, isEmpty);
      expect(
        Product.fromJson({
          ...base,
          'variants': [1, 'a', null],
        }).variants,
        isEmpty,
      );
      // A product without variants serializes exactly as before (no key).
      expect(Product.fromJson(base).toJson().containsKey('variants'), isFalse);
    });

    test('a variant with missing fields gets safe defaults', () {
      final v = ProductVariant.fromJson({});
      expect(v.id, '');
      expect(v.label, '');
      expect(v.barcode, '');
      expect(v.salePrice, isNull);
      expect(v.stockQty, 0);
      expect(v.isActive, isTrue);
      expect(v.effectivePrice(5000), 5000);
    });

    test('label and full name skip empty parts', () {
      const both = ProductVariant(id: 'a', productId: 'p', size: 'M', color: 'Qora');
      const sizeOnly = ProductVariant(id: 'b', productId: 'p', size: '42');
      const colorOnly = ProductVariant(id: 'c', productId: 'p', color: 'Qizil');
      const none = ProductVariant(id: 'd', productId: 'p', size: ' ', color: '');
      expect(both.label, 'M · Qora');
      expect(sizeOnly.label, '42');
      expect(colorOnly.label, 'Qizil');
      expect(none.label, '');
      expect(both.fullName('Futbolka'), 'Futbolka · M · Qora');
      expect(none.fullName('Futbolka'), 'Futbolka');
    });

    test('effectivePrice: own price wins, null falls back to the product price', () {
      const own = ProductVariant(id: 'a', productId: 'p', salePrice: 130000);
      const inherit = ProductVariant(id: 'b', productId: 'p');
      expect(own.effectivePrice(100000), 130000);
      expect(inherit.effectivePrice(100000), 100000);
    });

    test('variantByBarcode finds active variants only', () {
      final p = Product.fromJson(_shirtJson());
      expect(p.variantByBarcode('2000000012345')!.id, 'v1');
      expect(p.variantByBarcode(' 2000000012346 ')!.id, 'v2');
      expect(p.variantByBarcode('2000000012347'), isNull); // inactive
      expect(p.variantByBarcode('9999'), isNull);
      expect(p.variantByBarcode(''), isNull);
    });

    test('toJson / fromJson round trip keeps the variants (local cache)', () {
      final p = Product.fromJson(_shirtJson());
      final back = Product.fromJson(
        jsonDecode(jsonEncode(p.toJson())) as Map<String, dynamic>,
      );
      expect(back.variants, hasLength(3));
      expect(
        jsonEncode(back.variants.map((v) => v.toJson()).toList()),
        jsonEncode(p.variants.map((v) => v.toJson()).toList()),
      );
      expect(back.variants[0].salePrice, isNull);
      expect(back.variants[1].salePrice, 120000);
      expect(back.variants[2].isActive, isFalse);
      // copyWith keeps them too.
      expect(p.copyWith(stockQty: 1).variants, hasLength(3));
    });

    test('search matches an active variant barcode', () {
      final p = Product.fromJson(_shirtJson());
      expect(p.matchesQuery('2000000012345'), isTrue);
      expect(p.matchesQuery('2000000012347'), isFalse); // inactive
    });

    test('the variants module is available once configured on', () {
      final m = BusinessModules.fromJson({
        'business_type': 'clothing',
        'configured': true,
        'effective': ['variants', 'exchange', 'seasonal_discounts'],
      });
      expect(m.has('variants'), isTrue);
      expect(m.has('exchange'), isTrue);
      expect(m.has('seasonal_discounts'), isTrue);
      expect(BusinessModules.unknown.has('variants'), isTrue);
    });
  });

  group('matchProductCode', () {
    final shirt = Product.fromJson(_shirtJson());
    final water = _product('p1', '4780012345678', packBarcode: '4780012345679');

    test('product and pack barcodes win, as before', () {
      final unit = matchProductCode([water, shirt], ['4780012345678'])!;
      expect(unit.product.id, 'p1');
      expect(unit.matchedPackBarcode, isFalse);
      expect(unit.variant, isNull);
      final pack = matchProductCode([water, shirt], ['4780012345679'])!;
      expect(pack.matchedPackBarcode, isTrue);
    });

    test('a variant barcode resolves to its parent product', () {
      final hit = matchProductCode([water, shirt], ['2000000012345'])!;
      expect(hit.product.id, 'p-shirt');
      expect(hit.matchedPackBarcode, isFalse);
      expect(hit.variant!.label, 'M · Qora');
    });

    test('inactive variants and unknown codes match nothing', () {
      expect(matchProductCode([water, shirt], ['2000000012347']), isNull);
      expect(matchProductCode([water, shirt], ['0000000000000']), isNull);
    });

    test('a product barcode beats an equal variant barcode', () {
      final other = _product('p2', '2000000012345');
      final hit = matchProductCode([shirt, other], ['2000000012345'])!;
      expect(hit.product.id, 'p2');
      expect(hit.variant, isNull);
    });
  });

  test('stocktake scan of a variant barcode counts on the parent product', () async {
    SharedPreferences.setMockInitialValues({});
    FlutterSecureStorage.setMockInitialValues({});
    final c = AppController();
    await c.init(skipAuthForTest: true);
    c.products = [
      _product('p1', '4780012345678'),
      Product.fromJson(_shirtJson()),
    ];
    final scan = c.resolveStocktakeCode('2000000012346')!;
    expect(scan.product.id, 'p-shirt');
    expect(scan.matchedPackBarcode, isFalse);
    expect(scan.variant!.label, 'L');
    expect(c.resolveStocktakeCode('4780012345678')!.variant, isNull);
    expect(c.resolveStocktakeCode('2000000012347'), isNull);
  });
}
