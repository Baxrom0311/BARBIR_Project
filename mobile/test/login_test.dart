import 'dart:convert';

import 'package:baribiz_mobile/core/services/login_api.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/models/sync_event.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

Map<String, dynamic> _shop(String id, String name, String host, String tok) => {
  'shop_id': id,
  'store_name': name,
  'sync_url': 'https://$host',
  'sync_token': tok,
};

Future<AppController> _ctrl(
  Future<http.Response> Function(http.Request) h,
  List<http.Request> seen,
) async {
  SharedPreferences.setMockInitialValues({});
  FlutterSecureStorage.setMockInitialValues({});
  final c = AppController(
    httpClient: MockClient((r) {
      seen.add(r);
      return h(r);
    }),
  );
  await c.init();
  return c;
}

Future<http.Response> _srv(
  http.Request r, {
  int status = 200,
  Object? body,
  Map<String, String>? headers,
}) async {
  if (r.url.path == '/api/v1/auth/login') {
    return http.Response(
      jsonEncode(body ?? {}),
      status,
      headers: headers ?? {},
    );
  }
  return http.Response('{"status":"ok"}', 200);
}

void main() {
  const phone = '+998 90 123 45 67';

  test('success, single shop: request shape, phone persisted, activation via pairing path', () async {
    final seen = <http.Request>[];
    final c = await _ctrl(
      (r) => _srv(
        r,
        body: {
          'phone': '+998901234567',
          'shops': [_shop('s-123456', 'Baraka', 'pos.example.uz', 'bz1.a.tok')],
        },
      ),
      seen,
    );
    final res = await c.loginWithPassword(phone: phone, password: 'secret1');
    expect(res.ok, isTrue);
    expect(res.shops, hasLength(1));
    final req = seen.first;
    expect(req.url.toString(), 'https://pos.baribiz.uz/api/v1/auth/login');
    expect(req.headers.containsKey('Authorization'), isFalse);
    final sent = jsonDecode(req.body) as Map<String, dynamic>;
    expect(sent['phone'], '+998901234567');
    expect(sent['password'], 'secret1');
    expect(sent['kind'], 'phone');
    expect(sent['device_id'], isNotEmpty);
    expect(sent['device_name'], isNotEmpty);
    expect(c.ownerPhone, phone);
    expect(c.auditorName, phone);

    final h = await c.activateShopFromLogin(res.shops.single, confirmed: true);
    expect(h.dbStatus, isNot('invalid_qr'));
    expect(c.shopActivated, isTrue);
    expect(c.syncToken, 'bz1.a.tok');
    expect(c.storeName, 'Baraka');
  });

  test('success, several shops are all returned with id tail', () async {
    final c = await _ctrl(
      (r) => _srv(
        r,
        body: {
          'phone': '+998901234567',
          'shops': [
            _shop('shop-aaaaaa', 'A', 'pos.example.uz', 't1'),
            _shop('shop-bbbbbb', 'B', 'pos.example.uz', 't2'),
          ],
        },
      ),
      [],
    );
    final res = await c.loginWithPassword(phone: phone, password: 'x');
    expect(res.shops.map((s) => s.storeName), ['A', 'B']);
    expect(res.shops.first.shopIdTail, 'aaaaaa');
    expect(c.shopActivated, isFalse); // chooser decides; nothing activated yet
  });

  test('401 -> invalid credentials, phone not persisted', () async {
    final c = await _ctrl(
      (r) => _srv(r, status: 401, body: {'error': 'invalid_credentials'}),
      [],
    );
    final res = await c.loginWithPassword(phone: phone, password: 'bad');
    expect(res.ok, isFalse);
    expect(res.failure, LoginFailure.invalidCredentials);
    expect(res.message, contains("noto'g'ri"));
    expect(c.ownerPhone, isEmpty);
  });

  test('429 -> Retry-After seconds surfaced', () async {
    final c = await _ctrl(
      (r) => _srv(
        r,
        status: 429,
        body: {'error': 'too_many_attempts'},
        headers: {'retry-after': '42'},
      ),
      [],
    );
    final res = await c.loginWithPassword(phone: phone, password: 'x');
    expect(res.failure, LoginFailure.tooManyAttempts);
    expect(res.retryAfterSeconds, 42);
    expect(res.message, contains('42'));
  });

  test('501 -> accounts unsupported message', () async {
    final c = await _ctrl(
      (r) =>
          _srv(r, status: 501, body: {'error': 'accounts_require_postgresql'}),
      [],
    );
    final res = await c.loginWithPassword(phone: phone, password: 'x');
    expect(res.failure, LoginFailure.unsupported);
  });

  test('network error -> friendly message, no throw', () async {
    final c = await _ctrl((r) async => throw http.ClientException('down'), []);
    final res = await c.loginWithPassword(phone: phone, password: 'x');
    expect(res.failure, LoginFailure.network);
    expect(res.message, contains('Internet'));
  });

  test(
    'invalid phone / empty password / bad server url never hit the network',
    () async {
      final seen = <http.Request>[];
      final c = await _ctrl((r) => _srv(r), seen);
      expect(
        (await c.loginWithPassword(phone: '+998 90', password: 'x')).ok,
        isFalse,
      );
      expect(
        (await c.loginWithPassword(phone: phone, password: '')).ok,
        isFalse,
      );
      final bad = await c.loginWithPassword(
        phone: phone,
        password: 'x',
        baseUrl: 'http://evil.example.com',
      );
      expect(bad.failure, LoginFailure.badServer);
      expect(seen, isEmpty);
    },
  );

  test('shop switch via login keeps the confirm and queue guards', () async {
    final c = await _ctrl(
      (r) => _srv(
        r,
        body: {
          'phone': '+998901234567',
          'shops': [
            _shop('shop-1', 'Eski', 'pos.example.uz', 'bz1.old.tok'),
            _shop('shop-2', 'Yangi', 'pos.example.uz', 'bz1.new.tok'),
          ],
        },
      ),
      [],
    );
    final res = await c.loginWithPassword(phone: phone, password: 'x');
    final oldShop = res.shops[0];
    final newShop = res.shops[1];
    await c.activateShopFromLogin(oldShop, confirmed: true);
    expect(c.syncToken, 'bz1.old.tok');

    // Switching to another shop (different token) requires confirmation.
    var h = await c.activateShopFromLogin(newShop);
    expect(h.dbStatus, 'confirm_required');
    expect(c.syncToken, 'bz1.old.tok');

    // With queued events of the old shop an explicit discard decision is needed.
    c.outbox = [
      PendingOutboxEvent(
        id: 'e1',
        eventType: 'inventory_audit',
        entityId: 'e1',
        payload: const {},
        createdAt: '2026-12-16T00:00:00Z',
      ),
    ];
    h = await c.activateShopFromLogin(newShop, confirmed: true);
    expect(h.dbStatus, 'queue_decision');
    expect(c.syncToken, 'bz1.old.tok');
    expect(c.outbox, hasLength(1));

    h = await c.activateShopFromLogin(
      newShop,
      confirmed: true,
      discardQueued: true,
    );
    expect(c.syncToken, 'bz1.new.tok');
    expect(c.outbox, isEmpty);
  });
}
