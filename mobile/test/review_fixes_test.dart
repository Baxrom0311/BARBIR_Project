import 'dart:async';
import 'dart:convert';

import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/core/services/sync_logic.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/utils/formatters.dart';
import 'package:baribiz_mobile/core/utils/pairing_parser.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/sync_event.dart';
import 'package:baribiz_mobile/models/warehouse_movement.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

PendingOutboxEvent _ev(String id, {String type = 'inventory_audit'}) =>
    PendingOutboxEvent(
      id: id,
      eventType: type,
      entityId: id,
      payload: const {},
      createdAt: '2026-12-16T00:00:00Z',
    );

Map<String, dynamic> _prod({bool weighed = false}) => {
  'id': 'p1',
  'name': 'Cola',
  'barcode': '4780001',
  'pack_qty': 6,
  'stock_qty': 12,
  'sale_price': 9000,
  if (weighed) 'is_weighed': true,
};

/// Fake server; [handler] can override per host.
class _Srv {
  final pushes = <String, List<String>>{}; // host -> ids
  final auth = <String, String?>{}; // host -> last Authorization
  final licenseHeader = <String, String?>{};
  final Map<String, int> pushStatus = {};
  final Map<String, String> pushBody = {};
  final Set<String> down = {};
  List<Map<String, dynamic>> movements = [];
  Map<String, dynamic> product = _prod();
  final Set<String> rejectIds = {};

  Future<http.Response> handle(http.Request r) async {
    final host = r.url.host;
    if (down.contains(host)) throw TimeoutException('down');
    if (r.url.path == '/health') {
      return http.Response('{"status":"ok","version":"9"}', 200);
    }
    auth[host] = r.headers['Authorization'];
    licenseHeader[host] = r.headers['X-License-Token'];
    if (r.url.path == '/api/v1/sync/push') {
      final body = jsonDecode(r.body) as Map<String, dynamic>;
      final ids = (body['events'] as List)
          .map((e) => (e as Map)['id'].toString())
          .toList();
      (pushes[host] ??= []).addAll(ids);
      final status = pushStatus[host] ?? 200;
      return http.Response(
        pushBody[host] ??
            jsonEncode({
              'accepted_ids': ids.where((i) => !rejectIds.contains(i)).toList(),
              'rejected_ids': ids.where(rejectIds.contains).toList(),
            }),
        status,
      );
    }
    if (r.url.path == '/api/v1/products') {
      return http.Response(jsonEncode([product]), 200);
    }
    if (r.url.path == '/api/v1/movements') {
      return http.Response(jsonEncode(movements), 200);
    }
    return http.Response('[]', 200);
  }
}

Future<AppController> _ctrl(
  _Srv s, {
  Map<String, Object> prefs = const {},
  String cloud = 'https://pos.example.uz',
  String token = 'bz1.shop.token',
  String? lan,
}) async {
  SharedPreferences.setMockInitialValues({...prefs});
  FlutterSecureStorage.setMockInitialValues({});
  final c = AppController(httpClient: MockClient(s.handle));
  await c.init(skipAuthForTest: true);
  await c.updateSettings(
    newServerUrl: cloud,
    newSyncToken: token,
    newAuditorName: 'T',
    newLanUrl: lan,
  );
  return c;
}

Product _weighedProduct({int stock = 12500}) => Product(
  id: 'w1',
  name: 'Un',
  barcode: '2000001',
  category: 'Oziq',
  packQty: 1,
  stockQty: stock,
  minStockQty: 0,
  costPrice: 30000,
  salePrice: 40000,
  isMarked: false,
  isActive: true,
  createdAt: '2026-01-01T00:00:00Z',
  updatedAt: '2026-01-01T00:00:00Z',
  isWeighed: true,
);

void main() {
  group('1 rejected events', () {
    test('api: rejected ids are reported, not accepted', () async {
      final api = BariBizApiClient(
        baseUrl: 'https://x.uz',
        syncToken: 't',
        deviceId: 'd',
        client: MockClient(
          (_) async => http.Response(
            '{"accepted_ids":["a","b"],"rejected_ids":["b","c","zzz"]}',
            200,
          ),
        ),
      );
      final r = await api.pushSyncResult([_ev('a'), _ev('b'), _ev('c')]);
      expect(r.accepted, ['a']);
      expect(r.rejected.toSet(), {'b', 'c'});
      expect(r.handledNothing, isFalse);
    });

    test('controller: a rejected event does not block the queue', () async {
      final s = _Srv()..rejectIds.add('bad');
      final c = await _ctrl(s);
      c.outbox = [_ev('a'), _ev('bad'), _ev('b')];
      expect(await c.syncAll(), isTrue);
      expect(c.outbox, isEmpty);
      expect(c.failedEvents.map((e) => e.id), ['bad']);
      expect(c.products.single.name, 'Cola', reason: 'catalog refresh ran');
      expect(c.connectionStatusLine, contains('1 ta amal rad etildi'));
      final prefs = await SharedPreferences.getInstance();
      expect(prefs.getString('baribiz_failed_events'), contains('bad'));
      await c.clearFailedEvents();
      expect(c.failedEvents, isEmpty);
      expect(c.connectionStatusLine, isNot(contains('rad etildi')));
    });

    test('controller: only rejected ids in the batch also drain', () async {
      final s = _Srv()
        ..pushBody['pos.example.uz'] =
            '{"accepted_ids":[],"rejected_ids":["x"]}';
      final c = await _ctrl(s);
      c.outbox = [_ev('x')];
      expect(await c.syncAll(), isTrue);
      expect(c.outbox, isEmpty);
      expect(c.failedEvents, hasLength(1));
    });

    test('failedEvents list is bounded', () async {
      final s = _Srv();
      final c = await _ctrl(s);
      final ids = [for (var i = 0; i < 70; i++) 'e$i'];
      s.rejectIds.addAll(ids);
      c.outbox = [for (final i in ids) _ev(i)];
      await c.syncAll();
      expect(c.failedEvents.length, 50);
      expect(c.failedEvents.last.id, 'e69');
    });

    test('empty / non-JSON 200 stays transient', () async {
      final s = _Srv()..pushBody['pos.example.uz'] = 'OK';
      final c = await _ctrl(s);
      c.outbox = [_ev('a')];
      expect(await c.syncAll(), isFalse);
      expect(c.outbox, hasLength(1));
      expect(c.lastFailure, SyncFailureKind.transient);
    });
  });

  group('2 pairing host/token safety', () {
    const qrNoToken = 'baribiz://pair?url=https%3A%2F%2Fother.example.uz';

    test('new cloud host without token drops the old token', () async {
      final c = await _ctrl(_Srv());
      final plan = c.planPairing(qrNoToken)!;
      expect(plan.hostChanges, isTrue);
      expect(plan.newToken, '');
      expect(plan.host, 'other.example.uz');
      final res = await c.applyPairingCode(qrNoToken, confirmed: true);
      expect(res.dbStatus, isNot('confirm_required'));
      expect(c.syncToken, '');
      expect(c.cloudUrl, 'https://other.example.uz');
    });

    test('new cloud host with its own token uses it', () async {
      final c = await _ctrl(_Srv());
      await c.applyPairingCode('$qrNoToken&token=bz1.new.tok', confirmed: true);
      expect(c.syncToken, 'bz1.new.tok');
    });

    test(
      'switching host needs confirmation and changes nothing before',
      () async {
        final c = await _ctrl(_Srv());
        final res = await c.applyPairingCode(qrNoToken);
        expect(res.dbStatus, 'confirm_required');
        expect(res.pendingHost, 'other.example.uz');
        expect(c.cloudUrl, 'https://pos.example.uz');
        expect(c.syncToken, 'bz1.shop.token');
      },
    );

    test('same host, same token needs no confirmation', () async {
      final c = await _ctrl(_Srv());
      final plan = c.planPairing(
        'baribiz://pair?url=https%3A%2F%2Fpos.example.uz&token=bz1.shop.token',
      )!;
      expect(plan.needsConfirmation, isFalse);
    });

    test('credentials are never sent to an unconfirmed host', () async {
      final s = _Srv();
      // trusted-hosts list exists and does not contain the configured cloud host
      final c = await _ctrl(s, cloud: 'https://pos.example.uz');
      SharedPreferences.setMockInitialValues({
        'baribiz_cloud_url': 'https://stranger.example.uz',
        'baribiz_trusted_hosts': '["pos.baribiz.uz"]',
        'baribiz_sync_token': 'bz1.secret',
      });
      FlutterSecureStorage.setMockInitialValues({
        'baribiz_sync_token': 'bz1.secret',
        'baribiz_license_token': 'lic',
      });
      final c2 = AppController(httpClient: MockClient(s.handle));
      await c2.init(skipAuthForTest: true);
      expect(c2.syncToken, 'bz1.secret');
      expect(c2.isHostTrusted(c2.cloudUrl), isFalse);
      c2.outbox = [_ev('a')];
      await c2.syncAll();
      expect(s.auth['stranger.example.uz'], isNull);
      expect(s.licenseHeader['stranger.example.uz'], isNull);
      // after the user confirms (settings / pairing) the host is trusted and gets the token
      await c2.updateSettings(
        newServerUrl: 'https://other2.example.uz',
        newSyncToken: 'bz1.secret',
        newAuditorName: 'T',
      );
      await c2.syncAll();
      expect(s.auth['other2.example.uz'], 'Bearer bz1.secret');
      expect(c, isNotNull);
    });

    test('upgrade: hosts configured before are trusted', () async {
      final s = _Srv();
      SharedPreferences.setMockInitialValues({
        'baribiz_cloud_url': 'https://old.example.uz',
      });
      FlutterSecureStorage.setMockInitialValues({'baribiz_sync_token': 't'});
      final c = AppController(httpClient: MockClient(s.handle));
      await c.init(skipAuthForTest: true);
      expect(c.isHostTrusted('https://old.example.uz'), isTrue);
      expect(c.isHostTrusted('https://evil.example.uz'), isFalse);
    });
  });

  group('3 new product initial stock', () {
    Future<AppController> c0() async => _ctrl(_Srv());

    test('upsert has stock_qty 0 and a separate stock_adjust', () async {
      final c = await c0();
      final p = await c.upsertProduct(
        name: 'Fanta',
        barcode: '1112223',
        category: 'Ichimlik',
        packQty: 6,
        stockQty: 14,
        minStockQty: 0,
        costPrice: 5000,
        salePrice: 7000,
        isMarked: false,
      );
      expect(c.outbox.map((e) => e.eventType), [
        'product_upsert',
        'stock_adjust',
      ]);
      expect(c.outbox[0].payload['stock_qty'], 0);
      final adj = c.outbox[1].payload;
      expect(adj['product_id'], p.id);
      expect(adj['barcode'], '1112223');
      expect(adj['delta_base'], 14);
      expect(adj['reason'], 'initial');
      expect(adj['created_by'], 'T');
      expect(adj['id'], c.outbox[1].entityId);
      expect(adj['created_at'], isA<String>());
      expect(c.outbox[1].id, 'ev-${adj['id']}');
      // local stock applied once
      expect(c.products.single.stockQty, 14);
      expect(c.movements.first.qtyDelta, 14);
    });

    test('zero initial stock sends no stock_adjust', () async {
      final c = await c0();
      await c.upsertProduct(
        name: 'Fanta',
        barcode: '1112223',
        category: 'x',
        packQty: 1,
        stockQty: 0,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      expect(c.outbox.map((e) => e.eventType), ['product_upsert']);
    });

    test('editing never sends stock_qty; a stock change is a manual stock_adjust', () async {
      final c = await c0();
      final p = await c.upsertProduct(
        name: 'Fanta',
        barcode: '1112223',
        category: 'x',
        packQty: 1,
        stockQty: 5,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      c.outbox.clear();
      await c.upsertProduct(
        id: p.id,
        name: 'Fanta 2',
        barcode: '1112223',
        category: 'x',
        packQty: 1,
        stockQty: 99,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      // Stock 5 -> 99 is a signed delta event, never an absolute stock_qty (it used to be dropped).
      expect(c.outbox.map((e) => e.eventType), [
        'product_upsert',
        'stock_adjust',
      ]);
      expect(c.outbox.first.payload.containsKey('stock_qty'), isFalse);
      expect(c.outbox.last.payload['delta_base'], 94);
      expect(c.outbox.last.payload['reason'], 'manual');
    });
  });

  test('7 deleteProduct payload has no stock_qty', () async {
    final c = await _ctrl(_Srv());
    final p = await c.upsertProduct(
      name: 'Fanta',
      barcode: '1112223',
      category: 'x',
      packQty: 1,
      stockQty: 5,
      minStockQty: 0,
      costPrice: 0,
      salePrice: 7000,
      isMarked: false,
    );
    c.outbox.clear();
    await c.deleteProduct(p);
    final payload = c.outbox.single.payload;
    expect(payload.containsKey('stock_qty'), isFalse);
    expect(payload['is_active'], false);
  });

  group('4 weighed movements', () {
    test(
      'server movement keeps weighed from local copy and product cache',
      () async {
        final s = _Srv()
          ..product = _prod(weighed: true)
          ..movements = [
            {
              'id': 'in-1',
              'kind': 'kirim',
              'product_id': 'p1',
              'product_name': 'Cola',
              'barcode': '4780001',
              'qty_delta': 1500,
              'created_at': '2026-12-16T10:00:00Z',
            },
            {
              'id': 'in-2',
              'kind': 'kirim',
              'product_id': 'other',
              'product_name': 'Un',
              'barcode': '1',
              'qty_delta': 2500,
              'is_weighed': true,
              'created_at': '2026-12-16T09:00:00Z',
            },
            {
              'id': 'in-3',
              'kind': 'kirim',
              'product_id': 'plain',
              'product_name': 'Suv',
              'barcode': '2',
              'qty_delta': 3,
              'created_at': '2026-12-16T08:00:00Z',
            },
          ];
        final c = await _ctrl(s);
        c.movements = [
          WarehouseMovement(
            id: 'in-3',
            kind: 'kirim',
            productId: 'plain',
            productName: 'Suv',
            barcode: '2',
            qtyDelta: 3,
            totalUzs: 0,
            note: '',
            actor: '',
            createdAt: '2026-12-16T08:00:00Z',
            synced: false,
            isWeighed: false,
          ),
        ];
        await c.syncAll();
        WarehouseMovement m(String id) =>
            c.movements.firstWhere((e) => e.id == id);
        expect(m('in-1').isWeighed, isTrue, reason: 'looked up by productId');
        expect(m('in-2').isWeighed, isTrue, reason: 'is_weighed in JSON');
        expect(m('in-3').isWeighed, isFalse);
      },
    );

    test(
      'local weighed flag survives a server copy without is_weighed',
      () async {
        final s = _Srv()
          ..movements = [
            {
              'id': 'in-9',
              'kind': 'kirim',
              'product_id': 'gone',
              'qty_delta': 700,
              'created_at': '2026-12-16T10:00:00Z',
            },
          ];
        final c = await _ctrl(s);
        c.movements = [
          WarehouseMovement(
            id: 'in-9',
            kind: 'kirim',
            productId: 'gone',
            productName: 'Un',
            barcode: '',
            qtyDelta: 700,
            totalUzs: 0,
            note: '',
            actor: '',
            createdAt: '2026-12-16T10:00:00Z',
            synced: false,
            isWeighed: true,
          ),
        ];
        await c.syncAll();
        expect(c.movements.firstWhere((e) => e.id == 'in-9').isWeighed, isTrue);
      },
    );
  });

  group('5/6 per-route repair and 403', () {
    test('cloud 401 does not block the LAN route', () async {
      final s = _Srv();
      final c = await _ctrl(s, lan: 'http://192.168.1.5:8080');
      s.down.add('192.168.1.5');
      s.pushStatus['pos.example.uz'] = 401;
      c.outbox = [_ev('a')];
      await c.syncAll();
      expect(c.needsRepairCloud, isTrue);
      expect(c.needsRepairLan, isFalse);
      expect(c.connectionKind, ConnectionKind.needsPairing);
      expect(c.connectionStatusLine, contains('server'));
      // LAN comes back: a silent cycle must still run on LAN
      s.down.clear();
      expect(await c.syncAll(silent: true), isTrue);
      expect(s.pushes['192.168.1.5'], ['a']);
      expect(c.connectionKind, ConnectionKind.lan);
      expect(c.needsRepairCloud, isTrue);
      expect(c.connectionStatusLine, contains('server qayta ulanishni talab'));
    });

    test('LAN 401 does not block the cloud route', () async {
      final s = _Srv()..pushStatus['192.168.1.5'] = 401;
      final c = await _ctrl(s, lan: 'http://192.168.1.5:8080');
      c.outbox = [_ev('a')];
      await c.syncAll();
      expect(c.needsRepairLan, isTrue);
      expect(c.needsRepairCloud, isFalse);
      expect(c.connectionStatusLine, contains('Wi-Fi'));
      s.down.add('192.168.1.5');
      expect(await c.syncAll(silent: true), isTrue);
      expect(s.pushes['pos.example.uz'], ['a']);
    });

    test(
      'silent sync stops only when every configured route needs repair',
      () async {
        final s = _Srv()..pushStatus['pos.example.uz'] = 401;
        final c = await _ctrl(s);
        c.outbox = [_ev('a')];
        await c.syncAll();
        final n = s.pushes['pos.example.uz']!.length;
        expect(await c.syncAll(silent: true), isFalse);
        expect(s.pushes['pos.example.uz']!.length, n);
      },
    );

    test('403 is an auth failure, not transient', () async {
      final api = BariBizApiClient(
        baseUrl: 'https://x.uz',
        syncToken: 't',
        deviceId: 'd',
        client: MockClient((_) async => http.Response('', 403)),
      );
      for (final call in [
        () => api.pushSyncEvents([_ev('a')]),
        () => api.fetchProducts(),
      ]) {
        try {
          await call();
          fail('expected SyncException');
        } on SyncException catch (e) {
          expect(e.kind, SyncFailureKind.reauth);
        }
      }
      final s = _Srv()..pushStatus['pos.example.uz'] = 403;
      final c = await _ctrl(s);
      c.outbox = [_ev('a')];
      await c.syncAll();
      expect(c.needsRepairCloud, isTrue);
    });
  });

  group('8 outbox tied to the shop', () {
    const other =
        'baribiz://pair?url=https%3A%2F%2Fpos.example.uz&token=bz1.other.shop';

    test(
      'queue is tagged with the shop identity and cleared when empty',
      () async {
        final s = _Srv();
        final c = await _ctrl(s);
        c.outbox = [_ev('a')];
        await c.discardOutbox();
        expect(c.outboxShopId, '');
        await c.upsertProduct(
          name: 'Fanta',
          barcode: '1112223',
          category: 'x',
          packQty: 1,
          stockQty: 0,
          minStockQty: 0,
          costPrice: 0,
          salePrice: 7000,
          isMarked: false,
        );
        expect(c.outboxShopId, c.currentShopId);
        expect(c.outboxShopId, isNot(contains('bz1')));
      },
    );

    test(
      'pairing another shop with queued events asks first, then discards',
      () async {
        final s = _Srv();
        final c = await _ctrl(s);
        c.outbox = [_ev('old1'), _ev('old2')];
        final plan = c.planPairing(other)!;
        expect(plan.shopChanges, isTrue);
        expect(plan.needsQueueDecision, isTrue);
        expect(plan.queued, 2);

        var res = await c.applyPairingCode(other, confirmed: true);
        expect(res.dbStatus, 'queue_decision');
        expect(c.outbox, hasLength(2));
        expect(c.syncToken, 'bz1.shop.token');

        res = await c.applyPairingCode(
          other,
          confirmed: true,
          discardQueued: true,
        );
        expect(c.syncToken, 'bz1.other.shop');
        expect(c.outbox, isEmpty);
        expect(s.pushes.values.expand((e) => e), isNot(contains('old1')));
      },
    );

    test('a foreign queue is never pushed', () async {
      final s = _Srv();
      final c = await _ctrl(s);
      c.outbox = [_ev('a')];
      await c.upsertProduct(
        name: 'Fanta',
        barcode: '1112223',
        category: 'x',
        packQty: 1,
        stockQty: 0,
        minStockQty: 0,
        costPrice: 0,
        salePrice: 7000,
        isMarked: false,
      );
      // token changes by manual entry: queue now belongs to the old shop
      await c.updateSettings(
        newServerUrl: 'https://pos.example.uz',
        newSyncToken: 'bz1.different',
        newAuditorName: 'T',
      );
      expect(c.outboxIsForeign, isTrue);
      expect(await c.syncAll(), isFalse);
      expect(s.pushes, isEmpty);
      expect(c.lastError, contains("boshqa do'kon"));
      await c.discardOutbox();
      expect(c.outboxIsForeign, isFalse);
      expect(await c.syncAll(), isTrue);
    });

    test('legacy untagged queue is tagged on load', () async {
      final s = _Srv();
      SharedPreferences.setMockInitialValues({
        'baribiz_sync_outbox': jsonEncode([_ev('a').toJson()]),
      });
      FlutterSecureStorage.setMockInitialValues({});
      final c = AppController(httpClient: MockClient(s.handle));
      await c.init(skipAuthForTest: true);
      expect(c.outbox, hasLength(1));
      expect(c.outboxShopId, c.currentShopId);
    });

    test('shopIdentity differs per token and hides the token', () {
      final a = shopIdentity(token: 'bz1.a', host: 'h');
      final b = shopIdentity(token: 'bz1.b', host: 'h');
      expect(a, isNot(b));
      expect(a, hasLength(16));
      expect(
        shopIdentity(token: '', host: 'x'),
        isNot(shopIdentity(token: '', host: 'y')),
      );
    });
  });

  test('9 corrupt outbox entries are skipped, the rest is kept', () async {
    SharedPreferences.setMockInitialValues({
      'baribiz_sync_outbox': jsonEncode([
        _ev('a').toJson(),
        'garbage',
        42,
        {'id': 'x', 'payload': 'not-a-map'},
        _ev('b').toJson(),
        null,
      ]),
      'baribiz_cached_products': jsonEncode([_prod(), 'bad']),
    });
    FlutterSecureStorage.setMockInitialValues({});
    final c = AppController();
    await c.init(skipAuthForTest: true);
    expect(c.outbox.map((e) => e.id), ['a', 'b']);
    expect(c.products, hasLength(1));
    expect(c.skippedCorruptEntries, 5);
  });

  test('9b unparsable outbox JSON does not crash', () async {
    SharedPreferences.setMockInitialValues({'baribiz_sync_outbox': '{oops'});
    FlutterSecureStorage.setMockInitialValues({});
    final c = AppController();
    await c.init(skipAuthForTest: true);
    expect(c.outbox, isEmpty);
    expect(c.skippedCorruptEntries, 1);
  });

  group('10 weighed upper bound', () {
    test('constant equals the desktop', () {
      expect(kMaxWeighedGrams, 100000000);
      expect(kWeighedLimitMessage, contains('100 000 kg'));
    });

    test('intake, writeoff and stocktake refuse more than the limit', () async {
      final c = await _ctrl(_Srv());
      c.products = [_weighedProduct(stock: 0)];
      final p = c.products.first;
      await expectLater(
        c.recordQuickIntake(
          product: p,
          supplierName: '',
          packsQty: 0,
          unitsQty: kMaxWeighedGrams + 1,
          enteredAsPackCost: false,
          enteredPrice: 0,
          paidUzs: 0,
        ),
        throwsA(predicate((e) => e.toString().contains('100 000 kg'))),
      );
      // exactly the limit is fine
      await c.recordQuickIntake(
        product: p,
        supplierName: '',
        packsQty: 0,
        unitsQty: kMaxWeighedGrams,
        enteredAsPackCost: false,
        enteredPrice: 0,
        paidUzs: 0,
      );
      expect(c.products.first.stockQty, kMaxWeighedGrams);
      // stock + intake above the limit is refused too
      await expectLater(
        c.recordQuickIntake(
          product: c.products.first,
          supplierName: '',
          packsQty: 0,
          unitsQty: 1,
          enteredAsPackCost: false,
          enteredPrice: 0,
          paidUzs: 0,
        ),
        throwsException,
      );
      await c.startStocktake();
      await expectLater(
        c.addStocktakeCount(
          product: c.products.first,
          packs: 0,
          units: kMaxWeighedGrams + 1,
        ),
        throwsException,
      );
    });
  });

  group('11 hosts', () {
    String? url(String raw) => parsePairingCode(raw)?.serverUrl;

    test('cloud slot refuses localhost and .local hosts', () {
      for (final u in [
        'https://localhost',
        'https://localhost:8443',
        'https://pos.local',
        'https://my-pos.local:8443',
        'https://x.localhost',
        'https://127.0.0.1',
        'https://0.0.0.0',
        'https://169.254.1.1',
        'http://localhost:8080',
        'http://pos.local:8080',
        'http://127.0.0.1:8080',
      ]) {
        expect(
          parsePairingCode(
            'baribiz://pair?url=${Uri.encodeComponent(u)}&token=t',
          ),
          isNull,
          reason: u,
        );
        expect(parsePairingCode('{"url":"$u","token":"t"}'), isNull, reason: u);
        expect(parsePairingCode(u), isNull, reason: u);
      }
    });

    test('plain http only for private IPv4 literals (LAN slot)', () {
      expect(url('http://192.168.1.5:8080'), 'http://192.168.1.5:8080');
      expect(url('http://10.0.0.7:8080'), 'http://10.0.0.7:8080');
      expect(url('http://172.16.0.2'), 'http://172.16.0.2');
      expect(url('http://172.32.0.2'), isNull);
      expect(url('http://8.8.8.8'), isNull);
      expect(url('http://pos.example.uz'), isNull);
      expect(url('https://pos.example.uz'), 'https://pos.example.uz');
    });

    test('lan= with .local / localhost is dropped', () {
      for (final lan in ['http://pos.local:8080', 'http://localhost:8080']) {
        final cfg = parsePairingCode(
          'baribiz://pair?url=https%3A%2F%2Fc.uz&token=t&lan=${Uri.encodeComponent(lan)}',
        );
        expect(cfg, isNotNull);
        expect(cfg!.lanUrl, isNull, reason: lan);
      }
    });

    test('host helpers', () {
      expect(isPrivateLanHost('localhost'), isFalse);
      expect(isPrivateLanHost('pos.local'), isFalse);
      expect(isPrivateLanHost('127.0.0.1'), isFalse);
      expect(isPrivateLanHost('192.168.0.1'), isTrue);
      expect(isPublicCloudHost('pos.baribiz.uz'), isTrue);
      expect(isPublicCloudHost('localhost'), isFalse);
      expect(isPublicCloudHost('a.local'), isFalse);
      expect(isPublicCloudHost('192.168.1.1'), isFalse);
      expect(isPublicCloudHost('8.8.8.8'), isTrue);
    });

    test('settings refuse a local name for the cloud slot', () async {
      final c = await _ctrl(_Srv());
      await c.updateSettings(
        newServerUrl: 'https://pos.local',
        newSyncToken: 'bz1.shop.token',
        newAuditorName: 'T',
      );
      expect(c.cloudUrl, 'https://pos.example.uz');
    });
  });
}
