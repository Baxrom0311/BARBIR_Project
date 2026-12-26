import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/core/services/sync_logic.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/utils/pairing_parser.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/sync_event.dart';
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
  createdAt: '2026-12-16T00:00:00Z',
);

BariBizApiClient _api(
  Future<http.Response> Function(http.Request) handler, {
  String token = 'bz1.abc.def',
}) => BariBizApiClient(
  baseUrl: 'https://pos.example.uz/',
  syncToken: token,
  deviceId: 'mob-test-1',
  client: MockClient(handler),
);

Future<SyncException> _pushFailure(
  Future<http.Response> Function(http.Request) h,
) async {
  try {
    await _api(h).pushSyncEvents([_ev('a')]);
  } on SyncException catch (e) {
    return e;
  }
  fail('expected SyncException');
}

Map<String, dynamic> _prod(Map<String, dynamic> extra) => {
  'id': 'p1',
  'name': 'Cola 1.5L',
  'barcode': '4780001',
  'pack_qty': 6,
  'stock_qty': 12,
  'sale_price': 9000,
  ...extra,
};

/// Fake server for the controller: records pushes, serves one product and /health.
class _Server {
  _Server({this.pushStatus = 200, this.pushBody});
  int pushStatus;
  String? pushBody;
  final pushed = <String>[];
  final headers = <Map<String, String>>[];
  final hosts = <String>[];

  Future<http.Response> handle(http.Request r) async {
    hosts.add(r.url.host);
    headers.add(r.headers);
    if (r.url.path == '/health') {
      return http.Response('{"status":"ok","version":"9"}', 200);
    }
    if (r.url.path == '/api/v1/sync/push') {
      final body = jsonDecode(r.body) as Map<String, dynamic>;
      final ids = (body['events'] as List)
          .map((e) => (e as Map)['id'].toString())
          .toList();
      pushed.addAll(ids);
      return http.Response(
        pushBody ?? jsonEncode({'accepted_ids': ids, 'processed': ids.length}),
        pushStatus,
      );
    }
    if (r.url.path == '/api/v1/products') {
      return http.Response(jsonEncode([_prod({})]), 200);
    }
    return http.Response('[]', 200);
  }
}

Future<AppController> _controller(_Server s) async {
  SharedPreferences.setMockInitialValues({});
  FlutterSecureStorage.setMockInitialValues({});
  final c = AppController(httpClient: MockClient(s.handle));
  await c.init(skipAuthForTest: true);
  await c.updateSettings(
    newServerUrl: 'https://pos.example.uz',
    newSyncToken: 'bz1.shop.token',
    newAuditorName: 'Test',
  );
  return c;
}

void main() {
  group('push classification', () {
    test('401 -> reauth, 402 -> license, 409 -> conflict', () async {
      expect(
        (await _pushFailure((_) async => http.Response('', 401))).kind,
        SyncFailureKind.reauth,
      );
      expect(
        (await _pushFailure((_) async => http.Response('', 402))).kind,
        SyncFailureKind.license,
      );
      expect(
        (await _pushFailure((_) async => http.Response('', 409))).kind,
        SyncFailureKind.conflict,
      );
    });

    test('5xx, timeouts and socket errors are transient', () async {
      expect(
        (await _pushFailure((_) async => http.Response('', 503))).kind,
        SyncFailureKind.transient,
      );
      expect(
        (await _pushFailure((_) async => throw TimeoutException('t'))).kind,
        SyncFailureKind.transient,
      );
      expect(
        (await _pushFailure(
          (_) async => throw http.ClientException('no route'),
        )).kind,
        SyncFailureKind.transient,
      );
    });

    test('sends the opaque token and device id on every call', () async {
      final seen = <http.Request>[];
      final api = _api((r) async {
        seen.add(r);
        return http.Response(r.url.path.contains('products') ? '[]' : '{}', 200);
      });
      await api.pushSyncEvents([_ev('a')]);
      await api.fetchProducts();
      await api.fetchMovements();
      expect(seen, hasLength(3));
      for (final r in seen) {
        expect(r.headers['Authorization'], 'Bearer bz1.abc.def');
        expect(r.headers['X-Device-ID'], 'mob-test-1');
      }
    });

    test('fetchProducts: 401 reauth, non-JSON 200 transient', () async {
      Future<SyncException> fail(http.Response resp) async {
        try {
          await _api((_) async => resp).fetchProducts();
        } on SyncException catch (e) {
          return e;
        }
        throw StateError('no exception');
      }

      expect((await fail(http.Response('', 401))).kind, SyncFailureKind.reauth);
      expect(
        (await fail(http.Response('<html>', 200))).kind,
        SyncFailureKind.transient,
      );
      expect(
        (await fail(http.Response('{"a":1}', 200))).kind,
        SyncFailureKind.transient,
      );
    });
  });

  group('queue / ack logic', () {
    test('removeAcknowledged keeps unacknowledged events in order', () {
      final q = [_ev('a'), _ev('b'), _ev('c')];
      expect(removeAcknowledged(q, ['b', 'zzz']).map((e) => e.id), ['a', 'c']);
      expect(removeAcknowledged(q, const []).length, 3);
    });

    test('backoff grows exponentially, is jittered and capped', () {
      final r = Random(1);
      Duration d(int n) => backoffDelay(n, random: r);
      expect(backoffDelay(0), Duration.zero);
      for (var n = 1; n <= 4; n++) {
        final full = 4000 * (1 << (n - 1));
        final got = d(n).inMilliseconds;
        expect(got, inInclusiveRange(full ~/ 2, full), reason: 'n=$n');
      }
      expect(d(50).inMilliseconds, lessThanOrEqualTo(300000));
      expect(d(50).inMilliseconds, greaterThanOrEqualTo(150000));
    });

    test('controller: only accepted ids leave the persistent queue', () async {
      final s = _Server(pushBody: '{"accepted_ids":["a"]}');
      final c = await _controller(s);
      c.outbox = [_ev('a'), _ev('b')];
      final ok = await c.syncAll();
      expect(ok, isFalse); // b was not acknowledged -> retried
      expect(c.outbox.map((e) => e.id), ['b']);
      final prefs = await SharedPreferences.getInstance();
      expect(prefs.getString('baribiz_sync_outbox'), contains('"b"'));
      expect(prefs.getString('baribiz_sync_outbox'), isNot(contains('"a"')));
    });

    test('controller: empty 200 keeps queue and backs off', () async {
      final s = _Server(pushBody: '');
      final c = await _controller(s);
      c.outbox = [_ev('a')];
      expect(await c.syncAll(), isFalse);
      expect(c.outbox, hasLength(1));
      expect(c.isOnline, isFalse);
      final pushesAfterManual = s.pushed.length;
      // A silent (timer) call inside the backoff window does not hit the server.
      expect(await c.syncAll(silent: true), isFalse);
      expect(s.pushed.length, pushesAfterManual);
      expect(c.connectionKind, ConnectionKind.offline);
      expect(c.connectionStatusLine, contains('1 ta amal'));
    });

    test('controller: 401 needs re-pairing and stops silent syncs', () async {
      final s = _Server(pushStatus: 401, pushBody: '');
      final c = await _controller(s);
      c.outbox = [_ev('a')];
      await c.syncAll();
      expect(c.needsRepair, isTrue);
      expect(c.connectionKind, ConnectionKind.needsPairing);
      expect(c.outbox, hasLength(1));
      final n = s.pushed.length;
      await c.syncAll(silent: true);
      expect(s.pushed.length, n);
      // A new token clears the state.
      await c.updateSettings(
        newServerUrl: 'https://pos.example.uz',
        newSyncToken: 'bz1.other',
        newAuditorName: 'Test',
      );
      expect(c.needsRepair, isFalse);
    });

    test('controller: 402 message is shown to the user', () async {
      final s = _Server(pushStatus: 402, pushBody: '');
      final c = await _controller(s);
      c.outbox = [_ev('a')];
      await c.syncAll(silent: true);
      expect(c.lastFailure, SyncFailureKind.license);
      expect(c.connectionStatusLine, contains('litsenziya'));
      expect(c.outbox, hasLength(1));
    });

    test('controller: success drains queue, pulls catalog, uses cloud', () async {
      final s = _Server();
      final c = await _controller(s);
      c.outbox = [_ev('a'), _ev('b')];
      expect(await c.syncAll(), isTrue);
      expect(c.outbox, isEmpty);
      expect(c.isOnline, isTrue);
      expect(c.connectionKind, ConnectionKind.cloud);
      expect(c.products.single.name, 'Cola 1.5L');
      expect(s.pushed, ['a', 'b']);
      for (final h in s.headers.where((h) => h.containsKey('Authorization'))) {
        expect(h['Authorization'], 'Bearer bz1.shop.token');
        expect(h['X-Device-ID'], startsWith('mob-'));
      }
    });

    test('device id is generated once and persisted', () async {
      final s = _Server();
      final c = await _controller(s);
      final first = c.deviceId;
      expect(first, startsWith('mob-'));
      final c2 = AppController(httpClient: MockClient(s.handle));
      await c2.init(skipAuthForTest: true);
      expect(c2.deviceId, first);
    });
  });

  group('path selection', () {
    test('chooseRoute prefers a reachable LAN, else cloud, else none', () {
      expect(
        chooseRoute(
          lanUrl: 'http://192.168.1.5:8080',
          cloudUrl: 'https://c.uz',
          lanReachable: true,
        ),
        SyncRoute.lan,
      );
      expect(
        chooseRoute(
          lanUrl: 'http://192.168.1.5:8080',
          cloudUrl: 'https://c.uz',
          lanReachable: false,
        ),
        SyncRoute.cloud,
      );
      expect(
        chooseRoute(lanUrl: '', cloudUrl: 'https://c.uz', lanReachable: false),
        SyncRoute.cloud,
      );
      expect(
        chooseRoute(lanUrl: '', cloudUrl: '', lanReachable: false),
        SyncRoute.none,
      );
    });

    test('isLanUrl separates desktop from cloud addresses', () {
      expect(isLanUrl('http://192.168.1.5:8080'), isTrue);
      expect(isLanUrl('https://pos.baribiz.uz'), isFalse);
    });

    test('controller: LAN down -> cloud used, event sent once', () async {
      SharedPreferences.setMockInitialValues({});
      FlutterSecureStorage.setMockInitialValues({});
      final s = _Server();
      final hosts = <String>[];
      final c = AppController(
        httpClient: MockClient((r) async {
          hosts.add(r.url.host);
          if (r.url.host == '192.168.1.5') throw TimeoutException('lan');
          return s.handle(r);
        }),
      );
      await c.init(skipAuthForTest: true);
      await c.updateSettings(
        newServerUrl: 'https://pos.example.uz',
        newSyncToken: 'bz1.t',
        newAuditorName: 'T',
        newLanUrl: 'http://192.168.1.5:8080',
      );
      c.outbox = [_ev('only-once')];
      expect(await c.syncAll(), isTrue);
      expect(s.pushed, ['only-once']);
      expect(c.connectionKind, ConnectionKind.cloud);
    });

    test('controller: LAN reachable -> LAN used, cloud never contacted', () async {
      SharedPreferences.setMockInitialValues({});
      FlutterSecureStorage.setMockInitialValues({});
      final s = _Server();
      final c = AppController(httpClient: MockClient(s.handle));
      await c.init(skipAuthForTest: true);
      await c.updateSettings(
        newServerUrl: 'https://pos.example.uz',
        newSyncToken: 'bz1.t',
        newAuditorName: 'T',
        newLanUrl: 'http://192.168.1.5:8080',
      );
      c.outbox = [_ev('lan-1')];
      expect(await c.syncAll(), isTrue);
      expect(c.connectionKind, ConnectionKind.lan);
      expect(s.hosts.toSet(), {'192.168.1.5'});
      expect(s.pushed, ['lan-1']);
    });

    test('legacy single server url migrates to the right slot', () async {
      SharedPreferences.setMockInitialValues({
        'baribiz_server_url': 'http://192.168.1.9:8080',
      });
      FlutterSecureStorage.setMockInitialValues({});
      final c = AppController();
      await c.init(skipAuthForTest: true);
      expect(c.lanUrl, 'http://192.168.1.9:8080');
      expect(c.cloudUrl, AppController.defaultServerUrl);
    });
  });

  group('token and pairing', () {
    test('token is stored opaque (trimmed, no parsing)', () async {
      final s = _Server();
      final c = await _controller(s);
      await c.updateSettings(
        newServerUrl: 'https://pos.example.uz',
        newSyncToken: '  bz1.AbC-_.xyz=  ',
        newAuditorName: 'T',
      );
      expect(c.syncToken, 'bz1.AbC-_.xyz=');
    });

    test('pairing QR keeps its format and carries a shop token', () {
      final cfg = parsePairingCode(
        'baribiz://pair?url=https%3A%2F%2Fpos.example.uz&token=bz1.a.b&store=Do%27kon',
      );
      expect(cfg?.serverUrl, 'https://pos.example.uz');
      expect(cfg?.syncToken, 'bz1.a.b');
      expect(cfg?.lanUrl, isNull);
    });

    test('optional lan= is accepted for private hosts only', () {
      final ok = parsePairingCode(
        'baribiz://pair?url=https%3A%2F%2Fc.uz&token=t&lan=http%3A%2F%2F192.168.1.5%3A8080',
      );
      expect(ok?.lanUrl, 'http://192.168.1.5:8080');
      final bad = parsePairingCode(
        'baribiz://pair?url=https%3A%2F%2Fc.uz&token=t&lan=https%3A%2F%2Fevil.com',
      );
      expect(bad?.lanUrl, isNull);
    });
  });

  group('product fields sku / is_weighed', () {
    test('parsed, optional, unknown fields ignored', () {
      final p = Product.fromJson(
        _prod({'sku': ' SKU-7 ', 'is_weighed': true, 'future_field': {'x': 1}}),
      );
      expect(p.sku, 'SKU-7');
      expect(p.isWeighed, isTrue);
      expect(p.codeLine, '4780001 • SKU-7');
      final plain = Product.fromJson(_prod({}));
      expect(plain.sku, isNull);
      expect(plain.isWeighed, isFalse);
      expect(plain.codeLine, '4780001');
      expect(Product.fromJson(_prod({'sku': '  '})).sku, isNull);
    });

    test('search matches sku, barcode, name', () {
      final p = Product.fromJson(_prod({'sku': 'AB-12'}));
      expect(p.matchesQuery('ab-1'), isTrue);
      expect(p.matchesQuery('4780'), isTrue);
      expect(p.matchesQuery('cola'), isTrue);
      expect(p.matchesQuery('nope'), isFalse);
      expect(p.matchesQuery('  '), isTrue);
    });

    test('round trip keeps sku and is_weighed, copyWith keeps them', () {
      final p = Product.fromJson(_prod({'sku': 'S1', 'is_weighed': true}));
      final back = Product.fromJson(p.toJson());
      expect(back.sku, 'S1');
      expect(back.isWeighed, isTrue);
      final c = p.copyWith(stockQty: 1);
      expect(c.sku, 'S1');
      expect(c.isWeighed, isTrue);
      expect(Product.fromJson(_prod({})).toJson().containsKey('sku'), isFalse);
    });
  });
}
