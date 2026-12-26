import 'dart:convert';

import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/core/services/device_api.dart';
import 'package:baribiz_mobile/core/services/device_identity.dart';
import 'package:baribiz_mobile/core/services/sync_logic.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/utils/pairing_parser.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

http.Response _json(Object body, [int status = 200]) => http.Response(
  jsonEncode(body),
  status,
  headers: {'content-type': 'application/json'},
);

Future<AppController> _ctrl(
  http.Response Function(http.Request) h,
  List<http.Request> seen,
) async {
  SharedPreferences.setMockInitialValues({});
  FlutterSecureStorage.setMockInitialValues({});
  final c = AppController(
    httpClient: MockClient((r) async {
      seen.add(r);
      return h(r);
    }),
  );
  await c.init();
  return c;
}

Future<AppController> _paired(
  http.Response Function(http.Request) h,
  List<http.Request> seen,
) async {
  final c = await _ctrl(h, seen);
  await c.activateShopViaQr(
    'baribiz://pair?url=https://pos.baribiz.uz&token=bd1.s1.secret&store=Baraka',
    confirmed: true,
  );
  seen.clear();
  return c;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  legacyDevicesTests();
  group('parseQrAction', () {
    test('link', () {
      final a = parseQrAction(
        'baribiz://link?c=abcd-2345&u=https://pos.baribiz.uz/',
      );
      expect(a, isNotNull);
      expect(a!.kind, QrActionKind.link);
      expect(a.code, 'ABCD-2345');
      expect(a.serverUrl, 'https://pos.baribiz.uz');
    });
    test('link on a LAN host', () {
      final a = parseQrAction(
        'baribiz://link?c=ABCD-2345&u=http://192.168.1.5:8080',
      );
      expect(a?.serverUrl, 'http://192.168.1.5:8080');
    });
    test('login', () {
      final a = parseQrAction('baribiz://login?c=WXYZ-9876');
      expect(a?.kind, QrActionKind.login);
      expect(a?.code, 'WXYZ-9876');
      expect(a?.serverUrl, isNull);
    });
    test('hostile or malformed hosts are rejected like the pairing parser', () {
      for (final u in [
        'http://evil.example.com',
        'https://localhost',
        'https://127.0.0.1',
        'https://printer.local',
        'ftp://pos.baribiz.uz',
        '',
      ]) {
        expect(
          parseQrAction(
            'baribiz://link?c=ABCD-2345&u=${Uri.encodeComponent(u)}',
          ),
          isNull,
          reason: u,
        );
      }
      expect(parseQrAction('baribiz://link?c=ABCD-2345'), isNull);
      expect(
        parseQrAction('baribiz://link?c=%3Cscript%3E&u=https://pos.baribiz.uz'),
        isNull,
      );
      expect(parseQrAction('baribiz://login'), isNull);
      expect(
        parseQrAction('baribiz://pair?url=https://pos.baribiz.uz'),
        isNull,
      );
      expect(parseQrAction('https://pos.baribiz.uz'), isNull);
    });
    test('old pair format still works and link/login are not pairings', () {
      final cfg = parsePairingCode(
        'baribiz://pair?url=https://pos.baribiz.uz&token=t&store=S',
      );
      expect(cfg?.serverUrl, 'https://pos.baribiz.uz');
      expect(cfg?.syncToken, 't');
      expect(
        parsePairingCode(
          'baribiz://login?c=ABCD-2345&url=https://pos.baribiz.uz&token=x',
        ),
        isNull,
      );
      expect(
        parsePairingCode(
          'baribiz://link?c=ABCD-2345&url=https://pos.baribiz.uz',
        ),
        isNull,
      );
    });
  });

  group('device name', () {
    test('formats manufacturer + model', () {
      expect(
        formatDeviceName(manufacturer: 'samsung', model: 'SM-A155F'),
        'Samsung SM-A155F',
      );
      expect(
        formatDeviceName(manufacturer: 'XIAOMI', model: 'Redmi Note 12'),
        'Xiaomi Redmi Note 12',
      );
      expect(
        formatDeviceName(manufacturer: 'Google', model: 'Google Pixel 8'),
        'Google Pixel 8',
      );
      expect(formatDeviceName(manufacturer: '', model: ''), 'Telefon');
      expect(formatDeviceName(manufacturer: 'a' * 80, model: 'x').length, 60);
    });
    test('ios name', () {
      expect(
        formatIosDeviceName(name: 'Ali iPhone', machine: 'iPhone15,2'),
        'Ali iPhone (iPhone15,2)',
      );
      expect(
        formatIosDeviceName(name: '', machine: 'iPhone15,2'),
        'iPhone15,2',
      );
    });
  });

  group('claim', () {
    Future<DeviceApiResult<dynamic>> claim(
      http.Response Function(http.Request) h,
      List<http.Request> seen,
    ) {
      return claimLinkCode(
        client: MockClient((r) async {
          seen.add(r);
          return h(r);
        }),
        baseUrl: 'https://pos.baribiz.uz',
        code: 'ABCD-2345',
        deviceId: 'mob-1',
        deviceName: 'Samsung SM-A155F',
      );
    }

    test('success sends device fields and no auth', () async {
      final seen = <http.Request>[];
      final r = await claim(
        (_) => _json({
          'shop_id': 's1',
          'store_name': 'Baraka',
          'sync_url': 'https://pos.baribiz.uz',
          'sync_token': 'bd1.x.y',
        }),
        seen,
      );
      expect(r.ok, isTrue);
      expect(seen.single.url.path, '/api/v1/auth/link/claim');
      expect(seen.single.headers.containsKey('Authorization'), isFalse);
      expect(jsonDecode(seen.single.body), {
        'code': 'ABCD-2345',
        'device_id': 'mob-1',
        'device_name': 'Samsung SM-A155F',
        'kind': 'phone',
      });
      expect((r.value as dynamic).syncToken, 'bd1.x.y');
    });
    test('404 invalid_or_expired', () async {
      final r = await claim(
        (_) => _json({'error': 'invalid_or_expired'}, 404),
        [],
      );
      expect(r.error, DeviceApiError.invalidOrExpired);
    });
    test('429', () async {
      final r = await claim((_) => _json({'error': 'rate_limited'}, 429), []);
      expect(r.error, DeviceApiError.tooManyRequests);
    });
    test('bad body', () async {
      final r = await claim((_) => http.Response('nope', 200), []);
      expect(r.error, DeviceApiError.badResponse);
    });
  });

  group('approve', () {
    test('info + wrong match then success; deny sends approve:false', () async {
      final seen = <http.Request>[];
      var attempts = 0;
      final c = await _paired((r) {
        if (r.url.path == '/api/v1/auth/qr/info') {
          return _json({
            'device_name': 'Kassa 1',
            'device_kind': 'pos',
            'device_id_tail': 'ab12',
            'ip': '5.5.x.x',
            'requested_seconds_ago': 12,
            'expires_in': 100,
          });
        }
        if (r.url.path == '/api/v1/auth/qr/approve') {
          final b = jsonDecode(r.body) as Map;
          if (b['approve'] == false) return _json({'ok': true});
          attempts++;
          if (b['match'] != '47') return _json({'error': 'match_failed'}, 400);
          return _json({'ok': true, 'store_name': 'Baraka'});
        }
        return _json({'status': 'ok'});
      }, seen);
      expect(c.canApproveLogin, isTrue);

      final info = await c.loadQrRequest('WXYZ-9876');
      expect(info.value?.deviceName, 'Kassa 1');
      expect(info.value?.ip, '5.5.x.x');
      expect(info.value?.requestedSecondsAgo, 12);
      expect(seen.last.url.queryParameters['code'], 'WXYZ-9876');
      expect(seen.last.headers['Authorization'], 'Bearer bd1.s1.secret');

      final bad = await c.answerQr('WXYZ-9876', approve: true, match: '11');
      expect(bad.error, DeviceApiError.matchFailed);
      final ok = await c.answerQr('WXYZ-9876', approve: true, match: '47');
      expect(ok.value, 'Baraka');
      expect(attempts, 2);

      final deny = await c.answerQr('WXYZ-9876', approve: false);
      expect(deny.ok, isTrue);
      expect(jsonDecode(seen.last.body), {
        'code': 'WXYZ-9876',
        'approve': false,
      });
    });

    test('expired request is 404 invalid_or_expired', () async {
      final c = await _paired(
        (r) => _json({'error': 'invalid_or_expired'}, 404),
        [],
      );
      final r = await c.answerQr('X', approve: true, match: '47');
      expect(r.error, DeviceApiError.invalidOrExpired);
      expect(c.shopActivated, isTrue); // a 404 never clears credentials
    });
  });

  group('sessions', () {
    test('parsing and relative time', () {
      final list = parseSessions(
        jsonEncode({
          'sessions': [
            {
              'id': 'a1',
              'device_name': 'Samsung SM-A155F',
              'kind': 'phone',
              'created_at': '2026-12-01T10:00:00Z',
              'last_seen': '2026-12-18T09:50:00Z',
              'ip_masked': '5.5.x.x',
              'via': 'qr',
              'current': true,
            },
            {'bad': true},
          ],
        }),
      );
      expect(list, hasLength(1));
      expect(list!.single.current, isTrue);
      expect(list.single.via, 'qr');
      expect(parseSessions('[]'), isNull);
      final now = DateTime.utc(2026, 12, 18, 10, 0);
      expect(formatLastSeen(list.single.lastSeen, now: now), '10 daqiqa oldin');
      expect(formatLastSeen(now, now: now), 'hozir');
      expect(
        formatLastSeen(now.subtract(const Duration(hours: 5)), now: now),
        '5 soat oldin',
      );
      expect(
        formatLastSeen(now.subtract(const Duration(days: 3)), now: now),
        '3 kun oldin',
      );
    });

    test('list / revoke / revoke-others / logout requests', () async {
      final seen = <http.Request>[];
      final c = await _paired((r) {
        if (r.url.path == '/api/v1/sessions' && r.method == 'GET') {
          return _json({'sessions': []});
        }
        return _json({'ok': true});
      }, seen);
      expect((await c.loadSessions()).ok, isTrue);
      expect((await c.revokeSession('a1')).ok, isTrue);
      expect(seen.last.method, 'DELETE');
      expect(seen.last.url.path, '/api/v1/sessions/a1');
      expect((await c.revokeOthers()).ok, isTrue);
      expect(seen.last.url.path, '/api/v1/sessions/revoke-others');
      await c.logoutThisDevice();
      expect(seen.last.url.path, '/api/v1/auth/logout');
      expect(c.syncToken, isEmpty);
      expect(c.shopActivated, isFalse);
      expect(c.loginNotice, isNull);
    });
  });

  group('session_revoked', () {
    test(
      'device api 401 session_revoked clears credentials and sets notice',
      () async {
        final c = await _paired(
          (r) => _json({'error': 'session_revoked'}, 401),
          [],
        );
        final r = await c.loadSessions();
        expect(r.error, DeviceApiError.sessionRevoked);
        expect(c.syncToken, isEmpty);
        expect(c.shopActivated, isFalse);
        expect(c.authStage, 0);
        expect(c.loginNotice, 'Bu qurilma uzildi. Qayta kiring.');
      },
    );

    test('plain 401 (not revoked) does not clear credentials', () async {
      final c = await _paired((r) => _json({'error': 'unauthorized'}, 401), []);
      final r = await c.loadSessions();
      expect(r.error, DeviceApiError.unauthorized);
      expect(c.syncToken, 'bd1.s1.secret');
      expect(c.shopActivated, isTrue);
    });

    test(
      'sync 401 session_revoked clears credentials, keeps queued outbox',
      () async {
        var revoked = false;
        final c = await _paired((r) {
          if (r.url.path == '/health') return _json({'status': 'ok'});
          if (revoked) return _json({'error': 'session_revoked'}, 401);
          return _json([]);
        }, []);
        revoked = true;
        await c.syncAll();
        expect(c.syncToken, isEmpty);
        expect(c.shopActivated, isFalse);
        expect(c.loginNotice, kSessionRevokedMessage);
      },
    );

    test('api client maps the body to SyncException.sessionRevoked', () async {
      final api = BariBizApiClient(
        baseUrl: 'https://pos.baribiz.uz',
        syncToken: 'bd1.a.b',
        deviceId: 'd',
        client: MockClient(
          (_) async => _json({'error': 'session_revoked'}, 401),
        ),
      );
      await expectLater(
        api.fetchProducts(),
        throwsA(
          isA<SyncException>()
              .having((e) => e.sessionRevoked, 'sessionRevoked', isTrue)
              .having((e) => e.kind, 'kind', SyncFailureKind.reauth),
        ),
      );
    });
  });
}

void legacyDevicesTests() {
  test('legacy /devices rows become read-only Kassa entries', () {
    final rows = parseLegacyDevices(
      '{"devices":[{"device_id":"abc","kassa_no":2,"first_seen":"2026-12-18T10:00:00Z","last_seen":"2026-12-18T11:00:00Z"},{"device_id":""}]}',
    );
    expect(rows, isNotNull);
    expect(rows!.length, 1);
    expect(rows.first.deviceName, 'Kassa 2');
    expect(rows.first.kind, 'pos');
    expect(rows.first.legacy, isTrue);
    expect(rows.first.id, 'legacy:abc');
    expect(parseLegacyDevices('{"nope":1}'), isNull);
  });
}
