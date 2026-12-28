import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

import 'package:baribiz_mobile/core/services/price_lists_api.dart';
import 'package:baribiz_mobile/models/business_modules.dart';
import 'package:baribiz_mobile/models/price_lists.dart';

void main() {
  group('PriceLists', () {
    test('parses lists in order and customers, dropping bad rows', () {
      final p = PriceLists.fromJson({
        'lists': [
          {'id': 'pl-a', 'name': 'Usta', 'sort_order': 2, 'products': 0},
          {'id': 'pl-u', 'name': 'Ulgurji', 'sort_order': 1, 'products': 12},
          {'name': 'no id'},
          'junk',
        ],
        'customers': [
          {'customer_id': 'c-1', 'customer_name': 'Usta Karim', 'phone': '+998 90 123 45 67', 'price_list_id': 'pl-a'},
          {'customer_id': 'c-2', 'customer_name': 'Ali', 'price_list_id': 'chakana'},
          {'customer_name': 'no id'},
        ],
      });
      expect(p.lists.map((l) => l.name), ['Ulgurji', 'Usta']);
      expect(p.lists.first.products, 12);
      expect(p.customers.length, 2);
      expect(p.customers[1].priceListId, '', reason: 'chakana = retail');
      expect(p.nameOf('pl-a'), 'Usta');
      expect(p.nameOf(''), 'Chakana');
      expect(p.customersOf('pl-a').single.name, 'Usta Karim');
      expect(PriceLists.fromJson({}).lists, isEmpty);
    });

    test('product prices: tiers sorted, null price falls back to sale price', () {
      final rows = ProductPrice.listFromJson({
        'price_list_id': 'pl-u',
        'prices': [
          {
            'product_id': 'p-1',
            'product_name': 'Sement',
            'unit': 'dona',
            'sale_price': 60000,
            'price': 55000,
            'tiers': [
              {'min_qty': 50, 'price': 52000},
              {'min_qty': 10, 'price': 54000},
              {'min_qty': 0, 'price': 1},
            ],
          },
          {
            'product_id': 'p-2',
            'product_name': 'Kabel',
            'unit': 'metr',
            'sale_price': 4000,
            'price': null,
            'tiers': [
              {'min_qty': 100000, 'price': 3500},
            ],
          },
          {'product_name': 'no id'},
        ],
      });
      expect(rows.length, 2);
      final cement = rows[0];
      expect(cement.tiers.map((t) => t.minQty), [10, 50], reason: 'sorted, bad tier dropped');
      expect(cement.unitPriceFor(1), 55000);
      expect(cement.unitPriceFor(10), 54000);
      expect(cement.unitPriceFor(50), 52000);
      final cable = rows[1];
      expect(cable.price, isNull);
      expect(cable.measured, isTrue);
      expect(cable.unitPriceFor(99999), 4000, reason: 'below the tier: sale price');
      expect(cable.unitPriceFor(100000), 3500);
      expect(cable.qtyText(100000), '100');
      expect(cable.qtyText(2500), '2.5');
      expect(cement.qtyText(24), '24');
    });

    test('fetch: 200 parses, 404/501 is unsupported, 500 is an error', () async {
      final ok = MockClient((req) async {
        expect(req.url.path, '/api/v1/price-lists');
        expect(req.headers['Authorization'], 'Bearer tok');
        return http.Response(jsonEncode({'lists': [{'id': 'pl-u', 'name': 'Ulgurji'}], 'customers': []}), 200);
      });
      final r = await fetchPriceListsRequest(client: ok, baseUrl: 'https://x/', token: 'tok', deviceId: 'd');
      expect(r.data?.lists.single.name, 'Ulgurji');

      final old = MockClient((_) async => http.Response('', 404));
      expect((await fetchPriceListsRequest(client: old, baseUrl: 'https://x', token: 't', deviceId: 'd')).unsupported, isTrue);
      final local = MockClient((_) async => http.Response('{"error":"price_lists_unsupported"}', 501));
      expect((await fetchPriceListsRequest(client: local, baseUrl: 'https://x', token: 't', deviceId: 'd')).unsupported, isTrue);
      final broken = MockClient((_) async => http.Response('', 500));
      final fail = await fetchPriceListsRequest(client: broken, baseUrl: 'https://x', token: 't', deviceId: 'd');
      expect(fail.data, isNull);
      expect(fail.error, contains('500'));

      final prices = MockClient((req) async {
        expect(req.url.path, '/api/v1/price-lists/pl-u/prices');
        return http.Response(jsonEncode({'prices': [{'product_id': 'p-1', 'sale_price': 100}]}), 200);
      });
      final pr = await fetchProductPricesRequest(client: prices, baseUrl: 'https://x', token: 't', deviceId: 'd', listId: 'pl-u');
      expect(pr.data?.single.listPrice, 100);
    });
  });

  group('BusinessModules opt-in', () {
    test('wholesale and delivery are off until the profile turns them on', () {
      expect(BusinessModules.unknown.has('wholesale'), isFalse);
      expect(BusinessModules.unknown.has('delivery'), isFalse);
      expect(BusinessModules.unknown.has('nasiya'), isTrue);
      final building = BusinessModules.fromJson({
        'business_type': 'building',
        'configured': true,
        'effective': ['delivery', 'nasiya', 'reorder', 'suppliers_debt', 'weighed', 'wholesale'],
      });
      expect(building.has('wholesale'), isTrue);
      expect(building.has('delivery'), isTrue);
      expect(building.has('marking'), isFalse);
      expect(BusinessModules.built.containsAll(BusinessModules.optIn), isTrue);
    });
  });
}
