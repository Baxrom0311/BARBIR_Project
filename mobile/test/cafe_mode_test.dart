import 'dart:convert';

import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/shop_features.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

Map<String, dynamic> _json(Map<String, dynamic> extra) => {
  'id': 'p1',
  'name': 'Lavash',
  'barcode': '2000001',
  'pack_qty': 1,
  'stock_qty': 0,
  'min_stock_qty': 5,
  'sale_price': 30000,
  'cost_price': 0,
  ...extra,
};

Product _p(String id, {bool track = true, int stock = 0, int min = 5}) =>
    Product.fromJson(
      _json({
        'id': id,
        'barcode': 'bc-$id',
        'stock_qty': stock,
        'min_stock_qty': min,
        if (!track) 'track_stock': false,
      }),
    );

void main() {
  group('Product.trackStock JSON', () {
    test('absent means true and is not written back', () {
      final p = Product.fromJson(_json({}));
      expect(p.trackStock, isTrue);
      expect(p.isDish, isFalse);
      expect(p.toJson().containsKey('track_stock'), isFalse);
    });

    test('true from the server is not written back (shop cache unchanged)', () {
      final p = Product.fromJson(_json({'track_stock': true}));
      expect(p.trackStock, isTrue);
      expect(p.toJson().containsKey('track_stock'), isFalse);
    });

    test('false round-trips', () {
      final p = Product.fromJson(_json({'track_stock': false}));
      expect(p.trackStock, isFalse);
      expect(p.isDish, isTrue);
      final back = Product.fromJson(
        jsonDecode(jsonEncode(p.toJson())) as Map<String, dynamic>,
      );
      expect(back.toJson()['track_stock'], false);
      expect(back.trackStock, isFalse);
    });

    test('0 is read as a dish, copyWith keeps the flag', () {
      final p = Product.fromJson(_json({'track_stock': 0}));
      expect(p.trackStock, isFalse);
      expect(p.copyWith(stockQty: 3).trackStock, isFalse);
      expect(p.copyWith(trackStock: true).trackStock, isTrue);
    });
  });

  group('dish filters', () {
    test('dishes are never low or out of stock', () {
      final dish = _p('d', track: false, stock: 0);
      final low = _p('l', stock: 2, min: 5);
      final out = _p('o', stock: 0);
      expect(dish.isOutOfStock, isFalse);
      expect(dish.isLowStock, isFalse);
      expect(low.isLowStock, isTrue);
      expect(out.isOutOfStock, isTrue);
    });

    test('stockTrackedProducts drops dishes only', () {
      final list = [_p('a'), _p('d', track: false), _p('b')];
      expect(stockTrackedProducts(list).map((p) => p.id), ['a', 'b']);
    });
  });

  group('ShopFeatures', () {
    test('empty / absent / unknown = shop', () {
      expect(
        ShopFeatures.fromJson({'features': {}, 'updated_at': ''}).isCafe,
        isFalse,
      );
      expect(ShopFeatures.fromJson({}).businessType, 'shop');
      expect(
        ShopFeatures.fromJson({
          'features': {'business_type': 'bar'},
        }).businessType,
        'shop',
      );
      expect(ShopFeatures.shop.businessTypeLabel, "Do'kon");
    });

    test('fastfood / cafe from the server reply and the cache', () {
      final f = ShopFeatures.fromJson({
        'features': {'business_type': 'fastfood', 'menu_grid': true},
        'updated_at': '2026-12-26T10:00:00Z',
      });
      expect(f.isCafe, isTrue);
      expect(f.businessTypeLabel, 'Fast-food');
      final cached = ShopFeatures.fromJson(f.toJson());
      expect(cached.businessType, 'fastfood');
      expect(cached.raw['menu_grid'], true);
      expect(
        ShopFeatures.fromJson({
          'features': {'business_type': 'cafe'},
        }).businessTypeLabel,
        'Kafe',
      );
    });

    test('client returns null when the server has no endpoint', () async {
      final api = BariBizApiClient(
        baseUrl: 'http://192.168.1.5:8080',
        syncToken: 't',
        deviceId: 'd',
        client: MockClient((_) async => http.Response('{"error":"x"}', 404)),
      );
      expect(await api.fetchShopFeatures(), isNull);
      final ok = BariBizApiClient(
        baseUrl: 'https://x.test',
        syncToken: 't',
        deviceId: 'd',
        client: MockClient(
          (r) async => http.Response(
            r.url.path == '/api/v1/shop/features'
                ? '{"features":{"business_type":"cafe"},"updated_at":""}'
                : '{}',
            200,
          ),
        ),
      );
      expect((await ok.fetchShopFeatures())?.businessType, 'cafe');
    });
  });

  group('controller payloads', () {
    Future<AppController> ctrl() async {
      SharedPreferences.setMockInitialValues({});
      FlutterSecureStorage.setMockInitialValues({});
      final c = AppController();
      await c.init(skipAuthForTest: true);
      return c;
    }

    test('shop payload has no track_stock and the app is in shop mode', () async {
      final c = await ctrl();
      expect(c.isCafeMode, isFalse);
      await c.upsertProduct(
        name: 'Cola',
        barcode: '4780001',
        category: 'Ichimliklar',
        packQty: 6,
        stockQty: 12,
        minStockQty: 6,
        costPrice: 5000,
        salePrice: 7000,
        isMarked: false,
      );
      expect(c.outbox.first.payload.containsKey('track_stock'), isFalse);
    });

    test('cafe switch sends track_stock, a new dish starts with no stock', () async {
      final c = await ctrl();
      final dish = await c.upsertProduct(
        name: 'Lavash',
        barcode: '2000001',
        category: 'Taomlar',
        packQty: 1,
        stockQty: 5,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 30000,
        isMarked: false,
        trackStock: false,
      );
      expect(dish.trackStock, isFalse);
      expect(dish.stockQty, 0);
      expect(c.outbox, hasLength(1)); // no initial stock_adjust
      expect(c.outbox.first.payload['track_stock'], false);

      // An edit without the switch (null) keeps the flag locally and sends nothing.
      final edited = await c.upsertProduct(
        id: dish.id,
        name: 'Lavash katta',
        barcode: '2000001',
        category: 'Taomlar',
        packQty: 1,
        stockQty: 0,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 35000,
        isMarked: false,
      );
      expect(edited.trackStock, isFalse);
      expect(c.outbox.last.payload.containsKey('track_stock'), isFalse);

      // Turning the switch off again sends true explicitly.
      await c.upsertProduct(
        id: dish.id,
        name: 'Lavash katta',
        barcode: '2000001',
        category: 'Taomlar',
        packQty: 1,
        stockQty: 0,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 35000,
        isMarked: false,
        trackStock: true,
      );
      expect(c.outbox.last.payload['track_stock'], true);
    });

    test('deleting a dish does not send track_stock', () async {
      final c = await ctrl();
      final dish = await c.upsertProduct(
        name: 'Hot-dog',
        barcode: '2000002',
        category: 'Taomlar',
        packQty: 1,
        stockQty: 0,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 15000,
        isMarked: false,
        trackStock: false,
      );
      await c.deleteProduct(dish);
      expect(c.outbox.last.payload.containsKey('track_stock'), isFalse);
    });

    test('stocktake scan ignores dishes', () async {
      final c = await ctrl();
      await c.upsertProduct(
        name: 'Somsa',
        barcode: '2000003',
        category: 'Taomlar',
        packQty: 1,
        stockQty: 0,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 8000,
        isMarked: false,
        trackStock: false,
      );
      expect(c.resolveStocktakeCode('2000003'), isNull);
    });
  });
}
