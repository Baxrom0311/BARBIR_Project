import 'dart:convert';
import 'dart:math';

import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/core/services/login_api.dart';
import 'package:baribiz_mobile/core/services/outbox_store.dart';
import 'package:baribiz_mobile/core/services/sync_logic.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/utils/barcode_gen.dart';
import 'package:baribiz_mobile/core/utils/formatters.dart';
import 'package:baribiz_mobile/core/utils/pairing_parser.dart';
import 'package:baribiz_mobile/core/utils/pin_lock.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/sync_event.dart';
import 'package:flutter/widgets.dart' show AppLifecycleState;
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

PendingOutboxEvent _ev(String id) => PendingOutboxEvent(
  id: id,
  eventType: 'inventory_audit',
  entityId: id,
  payload: const {},
  createdAt: '2026-12-26T00:00:00Z',
);

Map<String, dynamic> _pj(int i, {Map<String, dynamic> extra = const {}}) => {
  'id': 'p$i',
  'name': 'Tovar $i',
  'barcode': 'bc$i',
  'pack_qty': 6,
  'stock_qty': 10,
  'sale_price': 9000,
  ...extra,
};

Product _prod(String id, String barcode, {int stock = 10}) => Product(
  id: id,
  name: 'Tovar $id',
  barcode: barcode,
  category: 'Suv',
  packQty: 1,
  stockQty: stock,
  minStockQty: 1,
  costPrice: 1000,
  salePrice: 2000,
  isMarked: false,
  isActive: true,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
);

/// Fake shop server: records pushed event ids, serves a fixed product list.
class _Fake {
  final pushed = <String>[];
  List<Map<String, dynamic>> products = [_pj(1)];
  Future<http.Response> handle(http.Request r) async {
    switch (r.url.path) {
      case '/health':
        return http.Response('{"status":"ok","version":"9"}', 200);
      case '/api/v1/sync/push':
        final body = jsonDecode(r.body) as Map<String, dynamic>;
        final ids = (body['events'] as List)
            .map((e) => (e as Map)['id'].toString())
            .toList();
        pushed.addAll(ids);
        return http.Response(jsonEncode({'accepted_ids': ids}), 200);
      case '/api/v1/products':
        return http.Response(jsonEncode(products), 200);
      case '/api/v1/auth/logout':
        return http.Response('{"ok":true}', 200);
      default:
        return http.Response('[]', 200);
    }
  }
}

Future<AppController> _ctrl(
  _Fake f, {
  Map<String, Object> prefs = const {},
  bool paired = true,
}) async {
  SharedPreferences.setMockInitialValues({...prefs});
  FlutterSecureStorage.setMockInitialValues({});
  final c = AppController(httpClient: MockClient(f.handle));
  await c.init(skipAuthForTest: true);
  if (paired) {
    await c.updateSettings(
      newServerUrl: 'https://pos.example.uz',
      newSyncToken: 'bz1.shop.token',
      newAuditorName: 'T',
    );
  }
  return c;
}

LoginShop _shop(String id, String token) => LoginShop(
  shopId: id,
  storeName: 'Do\'kon $id',
  syncUrl: 'https://pos.example.uz',
  syncToken: token,
);

Future<Product> _add(AppController c, {String barcode = '1112223'}) =>
    c.upsertProduct(
      name: 'Fanta',
      barcode: barcode,
      category: 'x',
      packQty: 1,
      stockQty: 0,
      minStockQty: 0,
      costPrice: 0,
      salePrice: 7000,
      isMarked: false,
    );

void main() {
  // lockApp / logout read the navigator key, which needs a binding (plain test() has none).
  TestWidgetsFlutterBinding.ensureInitialized();

  group('F1 shop identity from the server shop id', () {
    test('shopTag prefers the shop id, falls back to the legacy hash', () {
      final real = shopTag(shopId: 'shop-1', token: 'bd1.a', host: 'h');
      expect(real, 's:shop-1');
      expect(isRealShopTag(real), isTrue);
      expect(
        shopTag(shopId: 'shop-1', token: 'bd1.b', host: 'h'),
        real,
        reason: 'a new session token does not change the shop',
      );
      final legacy = shopTag(shopId: '', token: 'bd1.a', host: 'h');
      expect(isRealShopTag(legacy), isFalse);
      expect(legacy, shopIdentity(token: 'bd1.a', host: 'h'));
    });

    test('queueBelongsToOtherShop rules', () {
      expect(queueBelongsToOtherShop('', 's:a'), isFalse);
      expect(queueBelongsToOtherShop('s:a', ''), isFalse);
      expect(queueBelongsToOtherShop('s:a', 's:a'), isFalse);
      expect(queueBelongsToOtherShop('s:a', 's:b'), isTrue);
      // legacy queue + verified shop id: adopted
      expect(queueBelongsToOtherShop('0123456789abcdef', 's:a'), isFalse);
      // two legacy hashes that differ: other shop (old behaviour)
      expect(
        queueBelongsToOtherShop('0123456789abcdef', 'fedcba9876543210'),
        isTrue,
      );
      // real queue, current shop unknown (QR without shop id): not sent blindly
      expect(queueBelongsToOtherShop('s:a', 'fedcba9876543210'), isTrue);
    });

    test('pairing URI carries the shop id', () {
      final uri = _shop('shop-9', 'bd1.t').pairingUri;
      final cfg = parsePairingCode(uri)!;
      expect(cfg.shopId, 'shop-9');
      expect(cfg.syncToken, 'bd1.t');
      // old QR without shop: still parses
      expect(
        parsePairingCode('baribiz://pair?url=https%3A%2F%2Fpos.example.uz&token=t')!
            .shopId,
        isNull,
      );
      expect(
        parsePairingCode('{"url":"https://pos.example.uz","token":"t","shop_id":"x1"}')!
            .shopId,
        'x1',
      );
    });

    test('logout, then password re-login to the SAME shop: queue kept and sent',
        () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.activateShopFromLogin(_shop('shop-A', 'bd1.first'), confirmed: true);
      expect(c.shopId, 'shop-A');
      await _add(c);
      expect(c.outbox, hasLength(1));
      expect(c.outboxShopId, 's:shop-A');

      await c.logoutThisDevice();
      expect(c.syncToken, isEmpty);
      expect(c.outbox, hasLength(1), reason: 'unsent work stays');
      expect(c.shopId, 'shop-A');

      final h = await c.activateShopFromLogin(_shop('shop-A', 'bd1.second'));
      expect(h.dbStatus, isNot('queue_decision'));
      expect(c.syncToken, 'bd1.second');
      expect(c.outboxIsForeign, isFalse);
      expect(c.outbox, isEmpty, reason: 'drained by the sync after login');
      expect(f.pushed, hasLength(1));
    });

    test('re-login while signed in (token rotates, same shop) needs no decision',
        () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.activateShopFromLogin(_shop('shop-A', 'bd1.first'), confirmed: true);
      c.outbox = [_ev('e1')];
      final plan = c.planPairing(_shop('shop-A', 'bd1.second').pairingUri)!;
      expect(plan.shopChanges, isFalse);
      expect(plan.needsQueueDecision, isFalse);
      final other = c.planPairing(_shop('shop-B', 'bd1.third').pairingUri)!;
      expect(other.shopChanges, isTrue);
      expect(other.needsQueueDecision, isTrue);
    });

    test('queue of shop A is not sent into shop B without a decision', () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.activateShopFromLogin(_shop('shop-A', 'bd1.first'), confirmed: true);
      await _add(c);
      await c.logoutThisDevice();

      var h = await c.activateShopFromLogin(_shop('shop-B', 'bd1.b'));
      expect(h.dbStatus, 'queue_decision');
      expect(c.outbox, hasLength(1));
      expect(c.syncToken, isEmpty);
      expect(f.pushed, isEmpty);

      h = await c.activateShopFromLogin(
        _shop('shop-B', 'bd1.b'),
        discardQueued: true,
      );
      expect(c.syncToken, 'bd1.b');
      expect(c.shopId, 'shop-B');
      expect(c.outbox, isEmpty);
      expect(f.pushed, isEmpty);
    });

    test('legacy (token hash) queue is adopted by the first verified login',
        () async {
      final f = _Fake();
      final c = await _ctrl(
        f,
        paired: false,
        prefs: {
          'baribiz_sync_outbox': jsonEncode([_ev('old1').toJson()]),
          'baribiz_outbox_shop': shopIdentity(token: 'bd1.gone', host: 'x'),
        },
      );
      expect(c.outbox, hasLength(1));
      expect(isRealShopTag(c.outboxShopId), isFalse);

      final h = await c.activateShopFromLogin(
        LoginShop(
          shopId: 'shop-A',
          storeName: 'A',
          syncUrl: 'https://pos.baribiz.uz',
          syncToken: 'bd1.new',
        ),
      );
      expect(h.dbStatus, isNot('queue_decision'));
      expect(c.outboxIsForeign, isFalse);
      expect(c.outbox, isEmpty);
      expect(f.pushed, ['old1']);
    });

    test('shop id survives an app restart', () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.activateShopFromLogin(_shop('shop-A', 'bd1.first'), confirmed: true);
      final c2 = AppController(httpClient: MockClient(f.handle));
      await c2.init(skipAuthForTest: true);
      expect(c2.shopId, 'shop-A');
      expect(c2.currentShopId, 's:shop-A');
    });
  });

  group('F7 durable outbox', () {
    test('events and shop tag are one value, legacy list still loads', () {
      final raw = encodeOutbox('s:a', [_ev('1'), _ev('2')]);
      final snap = decodeOutbox(raw);
      expect(snap.shop, 's:a');
      expect(snap.events.map((e) => e.id), ['1', '2']);
      expect(snap.skipped, 0);

      final legacy = decodeOutbox(
        jsonEncode([_ev('x').toJson(), 'junk', 7]),
        legacyShop: 'abc',
      );
      expect(legacy.shop, 'abc');
      expect(legacy.events.map((e) => e.id), ['x']);
      expect(legacy.skipped, 2);

      expect(decodeOutbox('{oops').skipped, 1);
      expect(decodeOutbox('{"a":1}').skipped, 1);
      expect(decodeOutbox(null).events, isEmpty);
      // entries without an id are dropped silently, as before
      expect(
        decodeOutbox('{"events":[{"id":"","payload":{}}]}').events,
        isEmpty,
      );
    });

    test('controller writes ONE key and no separate shop key', () async {
      final f = _Fake();
      final c = await _ctrl(f);
      await _add(c);
      final prefs = await SharedPreferences.getInstance();
      final blob = jsonDecode(prefs.getString('baribiz_sync_outbox')!);
      expect(blob, isA<Map>());
      expect((blob as Map)['shop'], c.outboxShopId);
      expect((blob['events'] as List), hasLength(1));
      expect(prefs.getString('baribiz_outbox_shop'), isNull);

      final c2 = AppController(httpClient: MockClient(f.handle));
      await c2.init(skipAuthForTest: true);
      expect(c2.outbox.map((e) => e.id), c.outbox.map((e) => e.id));
      expect(c2.outboxShopId, c.outboxShopId);
    });
  });

  group('F2 manual stock edit', () {
    Future<Product> edit(
      AppController c,
      Product p,
      int stock, {
      int? base,
    }) => c.upsertProduct(
      id: p.id,
      name: p.name,
      barcode: p.barcode,
      category: 'x',
      packQty: 1,
      stockQty: stock,
      minStockQty: 0,
      costPrice: 0,
      salePrice: 7000,
      isMarked: false,
      baseStockQty: base,
    );

    test('a changed stock emits a signed stock_adjust (manual)', () async {
      final c = await _ctrl(_Fake());
      final p = await c.upsertProduct(
        name: 'Cola',
        barcode: '2223334',
        category: 'x',
        packQty: 1,
        stockQty: 38,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      c.outbox.clear();
      final e = await edit(c, p, 40);
      expect(e.stockQty, 40);
      expect(c.outbox.map((x) => x.eventType), [
        'product_upsert',
        'stock_adjust',
      ]);
      expect(c.outbox.first.payload.containsKey('stock_qty'), isFalse);
      final adj = c.outbox.last.payload;
      expect(adj['delta_base'], 2);
      expect(adj['reason'], 'manual');
      expect(adj['product_id'], p.id);
      expect(c.outbox.last.id, 'ev-${adj['id']}');
    });

    test('a decrease is negative; an unchanged stock emits no adjust', () async {
      final c = await _ctrl(_Fake());
      final p = await c.upsertProduct(
        name: 'Cola',
        barcode: '2223334',
        category: 'x',
        packQty: 1,
        stockQty: 38,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      c.outbox.clear();
      await edit(c, p, 30);
      expect(c.outbox.last.payload['delta_base'], -8);
      c.outbox.clear();
      await edit(c, c.products.first, 30);
      expect(c.outbox.map((x) => x.eventType), ['product_upsert']);
    });

    test('the delta is taken against the stock the form showed', () async {
      final c = await _ctrl(_Fake());
      final p = await c.upsertProduct(
        name: 'Cola',
        barcode: '2223334',
        category: 'x',
        packQty: 1,
        stockQty: 38,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      c.outbox.clear();
      // A sale arrived while the form was open: cache is 35 now, the form still shows 38.
      c.products[0] = c.products[0].copyWith(stockQty: 35);
      final e = await edit(c, p, 40, base: 38);
      expect(c.outbox.last.payload['delta_base'], 2);
      expect(e.stockQty, 37, reason: 'the concurrent sale is kept');
      // Saving only a name change with the stale form value must not touch the stock.
      c.outbox.clear();
      await edit(c, c.products.first, 38, base: 38);
      expect(c.outbox.map((x) => x.eventType), ['product_upsert']);
    });

    test('the manual correction survives the next catalog pull', () async {
      final f = _Fake();
      final c = await _ctrl(f);
      final p = await c.upsertProduct(
        name: 'Cola',
        barcode: '2223334',
        category: 'x',
        packQty: 1,
        stockQty: 38,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      await edit(c, p, 40);
      // product_upsert + initial adjust (new product), product_upsert + manual adjust (edit)
      expect(c.outbox, hasLength(4));
      expect(await c.syncAll(), isTrue);
      expect(f.pushed, hasLength(4));
      expect(c.outbox, isEmpty);
    });
  });

  group('F3 / F4 catalog pull', () {
    test('an unchanged silent poll writes nothing and notifies nobody', () async {
      final f = _Fake();
      final c = await _ctrl(f);
      expect(await c.syncAll(), isTrue);
      expect(await c.syncAll(silent: true), isTrue);
      var n = 0;
      c.addListener(() => n++);
      expect(await c.syncAll(silent: true), isTrue);
      expect(n, 0);
      // a change on the server is applied and announced
      f.products = [_pj(1), _pj(2)];
      expect(await c.syncAll(silent: true), isTrue);
      expect(c.products, hasLength(2));
      expect(n, greaterThan(0));
    });

    test('poll interval grows while nothing changes', () {
      expect(pollInterval(0), const Duration(seconds: 30));
      expect(pollInterval(2), const Duration(seconds: 30));
      expect(pollInterval(3), const Duration(seconds: 60));
      expect(pollInterval(9), const Duration(seconds: 60));
      expect(pollInterval(10), const Duration(seconds: 120));
      expect(pollInterval(500), const Duration(seconds: 120));
    });

    BariBizApiClient api(
      Future<http.Response> Function(http.Request) h,
    ) => BariBizApiClient(
      baseUrl: 'https://x.uz',
      syncToken: 't',
      deviceId: 'd',
      client: MockClient(h),
    );

    test('fetchCatalog: a short list is complete after ONE request', () async {
      var calls = 0;
      final r = await api((req) async {
        calls++;
        return http.Response(
          jsonEncode([for (var i = 0; i < 150; i++) _pj(i)]),
          200,
        );
      }).fetchCatalog();
      expect(r.products, hasLength(150));
      expect(r.complete, isTrue);
      expect(calls, 1);
    });

    test('fetchCatalog: a full page is completed through the snapshot pages',
        () async {
      final cursors = <String>[];
      final r = await api((req) async {
        if (req.url.path == '/api/v1/products') {
          return http.Response(
            jsonEncode([
              for (var i = 0; i < 200; i++)
                _pj(i, extra: {'expiry_date': '2027-01-01'}),
            ]),
            200,
          );
        }
        expect(req.url.path, '/api/v1/restore/snapshot');
        expect(req.url.queryParameters['section'], 'products');
        final cur = req.url.queryParameters['cursor'] ?? '';
        cursors.add(cur);
        if (cur.isEmpty) {
          return http.Response(
            jsonEncode({
              'items': [for (var i = 0; i < 250; i++) _pj(i)],
              'more': true,
              'next_cursor': 'c1',
            }),
            200,
          );
        }
        return http.Response(
          jsonEncode({
            'items': [for (var i = 250; i < 320; i++) _pj(i)],
            'more': false,
            'next_cursor': '',
          }),
          200,
        );
      }).fetchCatalog();
      expect(cursors, ['', 'c1']);
      expect(r.complete, isTrue);
      expect(r.products, hasLength(320));
      // expiry from the first page is kept where known
      expect(r.products.first.expiryDate, '2027-01-01');
    });

    test('fetchCatalog: snapshot unavailable on a full page is NOT complete',
        () async {
      final r = await api((req) async {
        if (req.url.path == '/api/v1/products') {
          return http.Response(
            jsonEncode([for (var i = 0; i < 200; i++) _pj(i)]),
            200,
          );
        }
        return http.Response('{"error":"nope"}', 404);
      }).fetchCatalog();
      expect(r.products, hasLength(200));
      expect(r.complete, isFalse);
    });

    test('an incomplete answer never removes cached products', () async {
      final f = _Fake()..products = [for (var i = 0; i < 200; i++) _pj(i)];
      final c = await _ctrl(f);
      c.products = [_prod('only-local', 'zz1')];
      // snapshot path answers '[]' (not an object): unavailable
      expect(await c.syncAll(), isTrue);
      expect(c.products, hasLength(201));
      expect(c.products.any((p) => p.id == 'only-local'), isTrue);
    });

    test('a complete answer replaces the cache', () async {
      final f = _Fake();
      final c = await _ctrl(f);
      c.products = [_prod('only-local', 'zz1')];
      expect(await c.syncAll(), isTrue);
      expect(c.products.map((p) => p.id), ['p1']);
    });

    test('app version header is sent when given', () async {
      String? seen;
      final a = BariBizApiClient(
        baseUrl: 'https://x.uz',
        syncToken: 't',
        deviceId: 'd',
        appVersion: '1.2.3',
        client: MockClient((req) async {
          seen = req.headers['X-App-Version'];
          return http.Response('[]', 200);
        }),
      );
      await a.fetchProducts();
      expect(seen, '1.2.3');
    });
  });

  group('F5 / F12 stocktake', () {
    test('finishing does not clamp the cached stock at 0', () async {
      final c = await _ctrl(_Fake());
      c.products = [_prod('a', '4780099900001', stock: 5)];
      await c.startStocktake();
      await c.addStocktakeCount(product: c.products[0], packs: 0, units: 0);
      // Counted 0 against an expected 5, and the stock fell to 2 meanwhile.
      c.products[0] = c.products[0].copyWith(stockQty: 2);
      await c.finishStocktake();
      expect(c.products[0].stockQty, -3);
    });
  });

  group('F8 logout wipes the shop cache', () {
    test('catalog, movements and the count draft are gone, the queue stays',
        () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.activateShopFromLogin(_shop('shop-A', 'bd1.first'), confirmed: true);
      await _add(c);
      c.products = [_prod('a', '111')];
      await c.startStocktake();
      expect(c.stocktake, isNotNull);
      expect(c.movements, isNotEmpty);

      await c.logoutThisDevice();
      expect(c.products, isEmpty);
      expect(c.movements, isEmpty);
      expect(c.stocktake, isNull);
      expect(c.outbox, hasLength(1));
      final prefs = await SharedPreferences.getInstance();
      expect(prefs.getString('baribiz_stocktake_draft'), isNull);
      expect(jsonDecode(prefs.getString('baribiz_cached_products')!), isEmpty);
    });

    test('session revoked wipes it the same way', () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.activateShopFromLogin(_shop('shop-A', 'bd1.first'), confirmed: true);
      c.products = [_prod('a', '111')];
      await c.handleSessionRevoked();
      expect(c.products, isEmpty);
      expect(c.syncToken, isEmpty);
    });
  });

  group('F9 PIN lock', () {
    test('lock duration escalates and is capped', () {
      expect(pinLockDuration(0), const Duration(seconds: 30));
      expect(pinLockDuration(1), const Duration(minutes: 2));
      expect(pinLockDuration(2), const Duration(minutes: 10));
      expect(pinLockDuration(3), const Duration(minutes: 30));
      expect(pinLockDuration(40), const Duration(minutes: 30));
      expect(pinLockDuration(-1), const Duration(seconds: 30));
    });

    test('background lock threshold', () {
      expect(shouldLockAfterBackground(const Duration(seconds: 20)), isFalse);
      expect(shouldLockAfterBackground(const Duration(minutes: 3)), isTrue);
      expect(shouldLockAfterBackground(const Duration(hours: 2)), isTrue);
    });

    test('failed tries survive killing the app', () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.saveSecurityPin('4821');
      c.lockApp();
      for (var i = 0; i < 4; i++) {
        expect(c.unlockWithPin('0000'), isFalse);
      }
      expect(c.pinLockRemainingSeconds, 0);
      // "kill" the app: a new controller reads the stored counters
      final c2 = AppController(httpClient: MockClient(f.handle));
      await c2.init();
      expect(c2.unlockWithPin('0000'), isFalse);
      expect(c2.pinLockRemainingSeconds, greaterThan(0));
      expect(c2.unlockWithPin('4821'), isFalse, reason: 'locked');
    });

    test('the lock itself survives a restart',
        () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      await c.saveSecurityPin('4821');
      c.lockApp();
      for (var i = 0; i < 5; i++) {
        c.unlockWithPin('0000');
      }
      expect(c.pinLockRemainingSeconds, greaterThan(0));
      final c2 = AppController(httpClient: MockClient(f.handle));
      await c2.init();
      expect(c2.pinLockRemainingSeconds, greaterThan(0));
    });

    test('a long stay in the background locks, a short one does not', () async {
      final f = _Fake();
      final c = await _ctrl(f, paired: false);
      final t0 = DateTime.utc(2026, 12, 26, 10);
      c.handleLifecycle(AppLifecycleState.paused, now: t0);
      c.handleLifecycle(
        AppLifecycleState.resumed,
        now: t0.add(const Duration(seconds: 40)),
      );
      expect(c.isAuthenticated, isTrue);
      c.handleLifecycle(AppLifecycleState.paused, now: t0);
      c.handleLifecycle(
        AppLifecycleState.resumed,
        now: t0.add(const Duration(minutes: 5)),
      );
      expect(c.isAuthenticated, isFalse);
    });
  });

  group('F10 barcode generation', () {
    test('EAN-13 check digit (known values)', () {
      expect(ean13CheckDigit('400638133393'), 1);
      expect(ean13CheckDigit('590123412345'), 7);
      expect(ean13CheckDigit('200000000000'), 8);
    });

    test('generated codes are valid EAN-13 in the 200 range', () {
      final r = Random(7);
      for (var i = 0; i < 200; i++) {
        final code = randomInternalBarcode(r);
        expect(code, hasLength(13));
        expect(code, startsWith('200'));
        expect(RegExp(r'^\d{13}$').hasMatch(code), isTrue);
        expect(ean13CheckDigit(code.substring(0, 12)), int.parse(code[12]));
      }
    });

    test('never returns a code that is already in use', () {
      final r = Random(1);
      final first = randomInternalBarcode(Random(1));
      final used = <String>{first};
      final got = generateInternalBarcode(used.contains, random: r);
      expect(got, isNot(first));
      expect(used.contains(got), isFalse);
    });

    test('does not wrap: many codes are all different', () {
      final r = Random(3);
      final seen = <String>{};
      for (var i = 0; i < 2000; i++) {
        final code = generateInternalBarcode(seen.contains, random: r);
        expect(seen.add(code), isTrue);
      }
    });

    test('gives up loudly instead of reusing a code', () {
      expect(
        () => generateInternalBarcode((_) => true, maxTries: 5),
        throwsException,
      );
    });

    test('an empty barcode in the form gets a fresh unique code', () async {
      final c = await _ctrl(_Fake());
      final a = await _add(c, barcode: '');
      final b = await _add(c, barcode: '');
      expect(a.barcode, isNot(b.barcode));
      expect(a.id, isNot(b.id), reason: 'no silent merge into another product');
      expect(a.barcode, startsWith('200'));
      expect(c.products, hasLength(2));
    });
  });

  group('F11 GS1 parser', () {
    test('EAN-13 stays EAN-13 (unchanged)', () {
      final p = parseScannerCode('0104780012345678215ABCdef123\x1d93ABCD');
      expect(p.barcode, '4780012345678');
      expect(p.lookupCodes.first, '4780012345678');
      expect(p.markingCode, '0104780012345678215ABCdef123<GS>93ABCD');
    });

    test('EAN-8, UPC-A and GTIN-14 candidates', () {
      final e8 = parseScannerCode('0100000012345670' '21ABC1234');
      expect(e8.lookupCodes, contains('12345670'));
      expect(e8.lookupCodes.first, '0000012345670');
      final upc = parseScannerCode('0100036000291452' '21XYZ98765');
      expect(upc.lookupCodes, contains('036000291452'));
      final g14 = parseScannerCode('0114780012345675' '21SERIAL001');
      expect(g14.barcode, '14780012345675');
      expect(g14.lookupCodes, ['14780012345675']);
    });

    test('plain barcodes are untouched', () {
      final p = parseScannerCode(' 4780012345678\r\n');
      expect(p.barcode, '4780012345678');
      expect(p.lookupCodes, ['4780012345678']);
    });

    test('catalog lookup finds short forms stored in the catalog', () async {
      final c = await _ctrl(_Fake());
      c.products = [
        _prod('e8', '12345670'),
        _prod('upc', '036000291452'),
        _prod('e13', '4780012345678'),
      ];
      expect(
        c.findProductByScannedCode('0100000012345670' '21ABC1234')?.product.id,
        'e8',
      );
      expect(
        c.findProductByScannedCode('0100036000291452' '21XYZ98765')?.product.id,
        'upc',
      );
      expect(
        c
            .findProductByScannedCode('0104780012345678' '215ABCdef123\x1d93AB')
            ?.product
            .id,
        'e13',
      );
      expect(c.findProductByScannedCode('0109999999999994' '21NOPE12345'), isNull);
    });
  });

  group('F17 Tashkent date', () {
    test('today is taken in UTC+5', () {
      final t = tashkentToday(DateTime.utc(2026, 12, 26, 20, 30));
      expect((t.year, t.month, t.day), (2026, 12, 27));
      expect(daysUntilDate('2026-12-27', t), 0);
    });
  });
}
