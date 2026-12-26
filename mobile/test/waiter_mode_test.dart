import 'dart:convert';

import 'package:baribiz_mobile/core/services/waiter_api.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/state/waiter_controller.dart';
import 'package:baribiz_mobile/core/utils/uuid_v7.dart';
import 'package:baribiz_mobile/features/waiter/modifier_sheet.dart';
import 'package:baribiz_mobile/models/cafe_waiter.dart';
import 'package:baribiz_mobile/models/shop_features.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

http.Response _json(Object body, [int status = 200]) => http.Response.bytes(
  utf8.encode(jsonEncode(body)),
  status,
  headers: {'content-type': 'application/json; charset=utf-8'},
);

const _menuJson = {
  'categories': [
    {
      'name': 'Lavash',
      'items': [
        {
          'product_id': 'p-lav',
          'name': 'Lavash katta',
          'price': 32000,
          'available': true,
          'modifier_group_ids': ['g1'],
        },
      ],
    },
  ],
  'modifier_groups': [
    {
      'id': 'g1',
      'name': "Qo'shimcha",
      'min_select': 0,
      'max_select': 3,
      'options': [
        {'product_id': 'm-cheese', 'name': 'Pishloq', 'price': 3000},
      ],
    },
  ],
};

Map<String, dynamic> _orderJson({String kitchen = 'printed'}) => {
  'id': 'o1',
  'table_id': 't1',
  'table_label': '5',
  'waiter': 'Ali',
  'guests': 2,
  'note': '',
  'opened_at': '2026-12-26T12:05:00+05:00',
  'total': 35000,
  'lines': [
    {
      'id': 'l1',
      'product_id': 'p-lav',
      'name': 'Lavash katta',
      'qty': 1,
      'price': 32000,
      'note': 'piyozsiz',
      'kitchen_sent_qty': 1,
      'is_modifier': false,
    },
    {
      'id': 'l2',
      'product_id': 'm-cheese',
      'name': 'Pishloq',
      'qty': 1,
      'price': 3000,
      'kitchen_sent_qty': 1,
      'is_modifier': true,
    },
  ],
  'kitchen': kitchen,
};

const _item = CafeMenuItem(
  productId: 'p-lav',
  name: 'Lavash katta',
  price: 32000,
  available: true,
  modifierGroupIds: ['g1'],
);

const _cheese = ModifierOption(productId: 'm-cheese', name: 'Pishloq', price: 3000);

ModifierGroup _group({int min = 0, int max = 3, int options = 3}) => ModifierGroup(
  id: 'g',
  name: 'Sous',
  minSelect: min,
  maxSelect: max,
  options: [
    for (var i = 0; i < options; i++)
      ModifierOption(productId: 'o$i', name: 'Opt $i', price: 1000),
  ],
);

void main() {
  group('ShopFeatures waiter flags', () {
    test('absent flags keep the waiter tab hidden', () {
      final f = ShopFeatures.fromJson({'business_type': 'cafe'});
      expect(f.isCafe, isTrue);
      expect(f.waiterApp, isFalse);
      expect(f.tables, isFalse);
      expect(f.showsWaiter, isFalse);
    });

    test('cafe + waiter_app + tables shows the tab; a shop never does', () {
      final f = ShopFeatures.fromJson({
        'features': {'business_type': 'cafe', 'waiter_app': true, 'tables': true},
      });
      expect(f.showsWaiter, isTrue);
      final shop = ShopFeatures.fromJson({
        'business_type': 'shop',
        'waiter_app': true,
        'tables': true,
      });
      expect(shop.showsWaiter, isFalse);
      final noTables = ShopFeatures.fromJson({
        'business_type': 'fastfood',
        'waiter_app': true,
        'tables': false,
      });
      expect(noTables.showsWaiter, isFalse);
      // Flags survive the local cache round trip.
      expect(ShopFeatures.fromJson(f.toJson()).showsWaiter, isTrue);
    });
  });

  group('JSON parsing', () {
    test('full menu', () {
      final m = CafeMenu.fromJson(Map<String, dynamic>.from(_menuJson));
      expect(m.categories, hasLength(1));
      final item = m.categories.first.items.first;
      expect(item.price, 32000);
      expect(item.available, isTrue);
      final groups = m.groupsFor(item);
      expect(groups.single.name, "Qo'shimcha");
      expect(groups.single.options.single.price, 3000);
    });

    test('stop-list label from the kassa', () {
      final stopped = CafeMenuItem.fromJson({
        'product_id': 'p1',
        'name': 'Lavash',
        'price': 30000,
        'available': false,
        'stop_reason': 'auto',
        'stop_label': 'xomashyo tugadi',
      });
      expect(stopped.available, isFalse);
      expect(stopped.stopped, isTrue);
      expect(stopped.unavailableLabel, 'xomashyo tugadi');
      final soldOut = CafeMenuItem.fromJson({
        'product_id': 'p2',
        'name': 'Cola',
        'price': 9000,
        'available': false,
      });
      expect(soldOut.stopped, isFalse);
      expect(soldOut.unavailableLabel, 'Tugagan');
    });

    test('menu with missing / odd fields never throws', () {
      expect(CafeMenu.fromJson({}).isEmpty, isTrue);
      final m = CafeMenu.fromJson({
        'categories': [
          {
            'items': [
              {'product_id': 7, 'name': 'Choy', 'price': '5000'},
              {'name': 'no id'},
              'garbage',
            ],
          },
          {'name': 'Empty', 'items': null},
        ],
        'modifier_groups': [
          {'id': 'g', 'options': null},
          {'name': 'no id'},
        ],
      });
      expect(m.categories, hasLength(1));
      expect(m.categories.first.name, 'Boshqa');
      final choy = m.categories.first.items.single;
      expect(choy.productId, '7');
      expect(choy.price, 5000);
      expect(choy.available, isTrue); // absent = available
      expect(choy.modifierGroupIds, isEmpty);
      // A group without options (or an unknown id) is never offered.
      final withGroup = CafeMenuItem(
        productId: 'x',
        name: 'x',
        price: 1,
        available: true,
        modifierGroupIds: const ['g', 'missing'],
      );
      expect(m.groupsFor(withGroup), isEmpty);
    });

    test('tables: free, busy and missing fields', () {
      final tables = CafeTable.listFromJson({
        'tables': [
          {
            'id': 't1',
            'label': '5',
            'zone': 'Zal',
            'seats': 4,
            'open_order_id': 'o1',
            'total': 96000,
            'opened_at': '2026-12-26T12:05:00+05:00',
            'waiter': 'Ali',
          },
          {'id': 't2', 'label': '6', 'open_order_id': null},
          {'id': 't3'},
          {'label': 'no id'},
        ],
      });
      expect(tables, hasLength(3));
      expect(tables[0].isBusy, isTrue);
      expect(tables[0].total, 96000);
      expect(tables[0].openedAt, isNotNull);
      expect(tables[1].isBusy, isFalse);
      expect(tables[1].total, 0);
      expect(tables[2].label, 't3'); // no label -> the id
      expect(tables[2].zone, '');
      expect(tables[2].openedAt, isNull);
      expect(CafeTable.listFromJson(null), isEmpty);
      expect(CafeTable.listFromJson({'tables': 'x'}), isEmpty);
    });

    test('order with lines, kitchen status and missing fields', () {
      final o = OpenOrder.fromJson(_orderJson(kitchen: 'failed'));
      expect(o.lines, hasLength(2));
      expect(o.lines.first.sentToKitchen, isTrue);
      expect(o.lines.first.note, 'piyozsiz');
      expect(o.lines.last.isModifier, isTrue);
      expect(o.kitchenFailed, isTrue);

      final bare = OpenOrder.fromJson({
        'id': 'o2',
        'lines': [
          {'name': 'Somsa', 'qty': 2, 'price': 6000},
        ],
      });
      expect(bare.total, 12000); // no total -> sum of lines
      expect(bare.guests, 0);
      expect(bare.kitchen, '');
      expect(bare.lines.single.kitchenSentQty, 0);
      expect(bare.lines.single.sentToKitchen, isFalse);
      expect(bare.lines.single.isModifier, isFalse);
    });
  });

  group('modifier min/max', () {
    test('optional group up to max', () {
      final g = _group(min: 0, max: 2);
      expect(g.validate(0), isNull);
      expect(g.validate(2), isNull);
      expect(g.validate(3), isNotNull);
      expect(g.isRequired, isFalse);
      expect(g.isSingle, isFalse);
    });

    test('required single choice', () {
      final g = _group(min: 1, max: 1);
      expect(g.isSingle, isTrue);
      expect(g.validate(0), contains('bittasini'));
      expect(g.validate(1), isNull);
      expect(g.validate(2), isNotNull);
    });

    test('max 0 = no limit (capped by options), broken min is clamped', () {
      final open = _group(min: 0, max: 0, options: 4);
      expect(open.maxAllowed, 4);
      expect(open.validate(4), isNull);
      final broken = _group(min: 5, max: 2);
      expect(broken.minAllowed, 2);
      expect(broken.validate(2), isNull);
      final negative = _group(min: -1, max: 1);
      expect(negative.minAllowed, 0);
    });

    test('selection over several groups reports the first problem', () {
      final a = ModifierGroup(
        id: 'a',
        name: 'Non',
        minSelect: 1,
        maxSelect: 1,
        options: const [ModifierOption(productId: 'n1', name: 'Oq', price: 0)],
      );
      final b = _group(min: 0, max: 1);
      expect(validateModifierSelection([a, b], {}), contains('Non'));
      expect(
        validateModifierSelection([a, b], {
          'a': {'n1'},
        }),
        isNull,
      );
      expect(
        validateModifierSelection([a, b], {
          'a': {'n1'},
          'g': {'o0', 'o1'},
        }),
        isNotNull,
      );
    });

    test('note chips compose in a fixed order', () {
      expect(composeDishNote({'sousiz', 'piyozsiz'}, ''), 'piyozsiz, sousiz');
      expect(composeDishNote({'achchiq'}, ' kam tuz '), 'achchiq, kam tuz');
      expect(composeDishNote({}, ''), '');
    });
  });

  group('draft -> POST body', () {
    test('buildOrderRequest matches the contract', () {
      final body = buildOrderRequest(
        clientRequestId: 'req-1',
        tableId: 't1',
        waiter: ' Ali ',
        guests: 2,
        lines: const [
          DraftLine(
            key: 'k1',
            productId: 'p-lav',
            name: 'Lavash katta',
            basePrice: 32000,
            qty: 2,
            note: 'piyozsiz ',
            modifiers: [_cheese],
          ),
          DraftLine(key: 'k2', productId: 'p-zero', name: 'x', basePrice: 1, qty: 0),
        ],
      );
      expect(body, {
        'client_request_id': 'req-1',
        'table_id': 't1',
        'waiter': 'Ali',
        'guests': 2,
        'note': '',
        'lines': [
          {
            'product_id': 'p-lav',
            'qty': 2,
            'note': 'piyozsiz',
            'modifier_product_ids': ['m-cheese'],
          },
        ],
        'send_to_kitchen': true,
      });
    });

    test('identical dishes merge, different notes do not', () {
      final w = WaiterController(api: () => null, waiterName: () => 'Ali');
      w.currentTableId = 't1';
      expect(w.addToDraft(_item, modifiers: const [_cheese], note: 'piyozsiz'), isTrue);
      expect(w.addToDraft(_item, modifiers: const [_cheese], note: 'piyozsiz'), isTrue);
      expect(w.addToDraft(_item, note: 'achchiq'), isTrue);
      expect(w.draft, hasLength(2));
      expect(w.draft.first.qty, 2);
      expect(w.draft.first.unitPrice, 35000);
      expect(w.draftTotal, 2 * 35000 + 32000);
      // Unavailable dishes are never added.
      const gone = CafeMenuItem(
        productId: 'g',
        name: 'Tugagan',
        price: 1,
        available: false,
        modifierGroupIds: [],
      );
      expect(w.addToDraft(gone), isFalse);
      w.dispose();
    });

    test('uuid v7 shape', () {
      final id = generateUuidV7(now: DateTime.utc(2026, 12, 26));
      expect(
        RegExp(r'^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$').hasMatch(id),
        isTrue,
      );
      expect(id.substring(0, 8), '01a2afa5'); // 2026-12-26T00:00Z = 0x01a2afa5ac00 ms
      expect(generateUuidV7(), isNot(generateUuidV7()));
    });
  });

  group('idempotent send', () {
    setUp(() {
      SharedPreferences.setMockInitialValues({});
    });

    WaiterController make(http.Client client, {List<String>? ids}) {
      var n = 0;
      final api = WaiterApi(
        baseUrl: 'http://192.168.1.5:8080',
        client: client,
        deviceId: 'dev',
        token: 'tok',
      );
      return WaiterController(
        api: () => api,
        waiterName: () => 'Ali',
        newRequestId: ids == null ? null : () => ids[n++],
      );
    }

    test('id kept on failure, same id re-sent, cleared on success', () async {
      final bodies = <Map<String, dynamic>>[];
      final headers = <Map<String, String>>[];
      var fail = true;
      final client = MockClient((req) async {
        expect(req.url.path, '/api/v1/cafe/orders');
        bodies.add(jsonDecode(req.body) as Map<String, dynamic>);
        headers.add(req.headers);
        if (fail) throw http.ClientException('no route');
        return _json(_orderJson());
      });
      final w = make(client, ids: ['req-A', 'req-B']);
      await w.load();
      w.currentTableId = 't1';
      w.draftTableId = 't1';
      w.addToDraft(_item, modifiers: const [_cheese], note: 'piyozsiz');

      final r1 = await w.send();
      expect(r1.ok, isFalse);
      expect(r1.error, WaiterError.network);
      expect(w.pending?.clientRequestId, 'req-A');
      expect(w.draftLocked, isTrue);
      expect(w.addToDraft(_item), isFalse); // locked while unconfirmed
      final prefs = await SharedPreferences.getInstance();
      expect(prefs.getString('baribiz_waiter_pending_order'), contains('req-A'));

      // App restarted: the pending order comes back with the same id.
      final w2 = make(client, ids: ['req-C']);
      await w2.load();
      expect(w2.pending?.clientRequestId, 'req-A');
      expect(w2.draft, hasLength(1));

      fail = false;
      final r2 = await w2.send();
      expect(r2.ok, isTrue);
      expect(bodies, hasLength(2));
      expect(bodies[0]['client_request_id'], 'req-A');
      expect(bodies[1]['client_request_id'], 'req-A');
      expect(bodies[1], bodies[0]); // byte-for-byte the same request
      expect(bodies[0]['lines'], [
        {
          'product_id': 'p-lav',
          'qty': 1,
          'note': 'piyozsiz',
          'modifier_product_ids': ['m-cheese'],
        },
      ]);
      expect(bodies[0]['waiter'], 'Ali');
      expect(bodies[0]['send_to_kitchen'], isTrue);
      expect(headers[0]['Authorization'], 'Bearer tok');
      expect(headers[0]['X-Device-ID'], 'dev');
      expect(w2.pending, isNull);
      expect(w2.draft, isEmpty);
      expect(w2.draftLocked, isFalse);
      expect(prefs.getString('baribiz_waiter_pending_order'), isNull);

      // The next order gets a new id.
      w2.currentTableId = 't1';
      w2.addToDraft(_item);
      await w2.send();
      expect(bodies.last['client_request_id'], 'req-C');
      w.dispose();
      w2.dispose();
    });

    test('5xx keeps the id; 422 releases the cart with the kassa message', () async {
      var status = 503;
      final ids = <String>[];
      final client = MockClient((req) async {
        ids.add((jsonDecode(req.body) as Map)['client_request_id'] as String);
        if (status == 422) {
          return _json({'error': 'validation', 'message': 'Taom topilmadi'}, 422);
        }
        return _json({'error': 'x'}, status);
      });
      final w = make(client, ids: ['r1', 'r2']);
      await w.load();
      w.currentTableId = 't1';
      w.addToDraft(_item);
      await w.send();
      expect(w.pending?.clientRequestId, 'r1');
      status = 422;
      final r = await w.send();
      expect(ids, ['r1', 'r1']);
      expect(r.error, WaiterError.validation);
      expect(r.message, 'Taom topilmadi');
      expect(w.pending, isNull);
      expect(w.draftLocked, isFalse);
      expect(w.draft, hasLength(1)); // kept for fixing
      expect(w.sendError, 'Taom topilmadi');
      w.dispose();
    });

    test('discarding an unconfirmed send unlocks the cart', () async {
      final client = MockClient((_) async => throw http.ClientException('x'));
      final w = make(client, ids: ['r1']);
      await w.load();
      w.currentTableId = 't1';
      w.addToDraft(_item);
      await w.send();
      expect(w.draftLocked, isTrue);
      await w.discardPending();
      expect(w.draftLocked, isFalse);
      expect(w.draft, hasLength(1));
      final prefs = await SharedPreferences.getInstance();
      expect(prefs.getString('baribiz_waiter_pending_order'), isNull);
      w.dispose();
    });

    test('a pending order of another shop is dropped on load', () async {
      SharedPreferences.setMockInitialValues({
        'baribiz_waiter_pending_order': jsonEncode(
          PendingWaiterOrder(
            clientRequestId: 'old',
            tableId: 't1',
            tableLabel: '5',
            body: const {'client_request_id': 'old', 'table_id': 't1', 'lines': []},
            lines: const [],
            shop: 's:shop-A',
          ).toJson(),
        ),
      });
      final w = WaiterController(
        api: () => null,
        waiterName: () => 'Ali',
        shopTag: () => 's:shop-B',
      );
      await w.load();
      expect(w.pending, isNull);
      w.dispose();
    });

    test('no waiter name: nothing is sent and no id is reserved', () async {
      var calls = 0;
      final api = WaiterApi(
        baseUrl: 'http://192.168.1.5:8080',
        client: MockClient((_) async {
          calls++;
          return _json(_orderJson());
        }),
        deviceId: 'dev',
      );
      final w = WaiterController(api: () => api, waiterName: () => ' ');
      await w.load();
      w.currentTableId = 't1';
      w.addToDraft(_item);
      final r = await w.send();
      expect(r.ok, isFalse);
      expect(calls, 0);
      expect(w.pending, isNull);
      w.dispose();
    });
  });

  group('kassa client', () {
    test('404 on menu means the kassa has no waiter API yet', () async {
      final api = WaiterApi(
        baseUrl: 'http://192.168.1.5:8080/',
        client: MockClient((req) async {
          expect(req.url.toString(), 'http://192.168.1.5:8080/api/v1/cafe/menu');
          return _json({'error': 'not_found'}, 404);
        }),
        deviceId: 'd',
      );
      final r = await api.fetchMenu();
      expect(r.error, WaiterError.notAvailable);
    });

    test('409 busy table and 401 re-pair', () async {
      var status = 409;
      final api = WaiterApi(
        baseUrl: 'http://192.168.1.5:8080',
        client: MockClient((_) async => _json({'error': 'table_busy_other_waiter'}, status)),
        deviceId: 'd',
      );
      final r = await api.sendOrder({'client_request_id': 'x'});
      expect(r.error, WaiterError.tableBusy);
      expect(r.definitelyRejected, isTrue);
      status = 401;
      final r2 = await api.sendOrder({'client_request_id': 'x'});
      expect(r2.error, WaiterError.unauthorized);
      expect(r2.definitelyRejected, isFalse);
    });

    test('tables and order are fetched from the kassa', () async {
      final api = WaiterApi(
        baseUrl: 'http://192.168.1.5:8080',
        client: MockClient((req) async {
          if (req.url.path == '/api/v1/cafe/tables') {
            return _json({
              'tables': [
                {'id': 't1', 'label': '5', 'open_order_id': 'o1', 'total': 35000},
              ],
            });
          }
          if (req.url.path == '/api/v1/cafe/orders/o1') return _json(_orderJson());
          if (req.url.path == '/api/v1/cafe/menu') return _json(_menuJson);
          return _json({}, 404);
        }),
        deviceId: 'd',
      );
      final w = WaiterController(api: () => api, waiterName: () => 'Ali');
      await w.refreshTables();
      expect(w.tables.single.isBusy, isTrue);
      await w.openTable(w.tables.single);
      expect(w.order?.id, 'o1');
      expect(w.order?.lines.first.sentToKitchen, isTrue);
      expect(w.guests, 2); // taken from the open order
      expect(w.isPolling, isTrue); // the order screen polls
      w.closeTable();
      expect(w.isPolling, isFalse);
      w.dispose();
    });
  });

  group('base URL', () {
    Future<AppController> ctrl() async {
      SharedPreferences.setMockInitialValues({});
      FlutterSecureStorage.setMockInitialValues({});
      final c = AppController();
      await c.init(skipAuthForTest: true);
      return c;
    }

    test('cloud-only pairing has no waiter client', () async {
      final c = await ctrl();
      expect(c.lanUrl, isEmpty);
      expect(c.waiterApi(), isNull);
      final w = c.createWaiterController();
      expect(w.notPaired, isTrue);
      await w.refreshTables();
      expect(w.tablesErrorKind, WaiterError.notPaired);
      w.dispose();
      c.dispose();
    });

    test('the kassa Wi-Fi address is used, with the token', () async {
      final c = await ctrl();
      await c.updateSettings(
        newServerUrl: 'http://192.168.1.5:8080',
        newSyncToken: 'tok-123',
        newAuditorName: 'Ali',
      );
      final api = c.waiterApi();
      expect(api, isNotNull);
      expect(api!.baseUrl, 'http://192.168.1.5:8080');
      expect(api.token, 'tok-123');
      await c.setWaiterName(' Vali ');
      expect(c.waiterName, 'Vali');
      c.dispose();
    });
  });
}
