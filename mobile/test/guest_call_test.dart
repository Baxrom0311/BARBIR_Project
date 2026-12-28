import 'dart:convert';

import 'package:baribiz_mobile/core/services/waiter_api.dart';
import 'package:baribiz_mobile/core/state/waiter_controller.dart';
import 'package:baribiz_mobile/features/waiter/waiter_screen.dart';
import 'package:baribiz_mobile/models/guest_call.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

http.Response _json(Object body, [int status = 200]) => http.Response.bytes(
  utf8.encode(jsonEncode(body)),
  status,
  headers: {'content-type': 'application/json; charset=utf-8'},
);

const _callsJson = {
  'enabled': true,
  'calls': [
    {
      'id': 'c1',
      'table_id': 't5',
      'table_label': '5',
      'kind': 'bill',
      'text': "Stol 5: hisob so'ralmoqda",
      'created_at': '2026-12-27T12:00:00Z',
    },
    {'id': 'c2', 'table_label': 'Ayvon-1', 'kind': 'waiter', 'created_at': 'bad'},
    {'id': '', 'kind': 'waiter'},
    'junk',
  ],
};

WaiterController _make(http.Client client) {
  final api = WaiterApi(
    baseUrl: 'http://192.168.1.5:8080',
    client: client,
    deviceId: 'dev',
    token: 'tok',
  );
  return WaiterController(api: () => api, waiterName: () => 'Ali');
}

void main() {
  group('GuestCall model', () {
    test('parses the kassa list, skips bad entries, builds a title', () {
      final list = GuestCallList.fromJson(_callsJson)!;
      expect(list.enabled, isTrue);
      expect(list.calls, hasLength(2));
      final bill = list.calls[0];
      expect(bill.isBill, isTrue);
      expect(bill.tableId, 't5');
      expect(bill.title, "Stol 5: hisob so'ralmoqda");
      expect(bill.ageText(DateTime.utc(2026, 12, 27, 12, 3, 10)), '3 daq oldin');
      expect(bill.ageText(DateTime.utc(2026, 12, 27, 12, 0, 20)), 'hozirgina');
      final waiter = list.calls[1];
      expect(waiter.isBill, isFalse);
      expect(waiter.title, 'Stol Ayvon-1: ofitsiant chaqirilmoqda');
      expect(waiter.createdAt, isNull);
      expect(waiter.ageText(DateTime.now()), '');
      expect(GuestCallList.fromJson('x'), isNull);
      expect(GuestCallList.fromJson({'enabled': false})!.calls, isEmpty);
    });
  });

  group('WaiterController guest calls', () {
    test('refresh lists calls; disabled or an old kassa (404) shows none', () async {
      var reply = _json(_callsJson);
      final client = MockClient((req) async {
        expect(req.url.path, '/api/v1/cafe/calls');
        expect(req.headers['Authorization'], 'Bearer tok');
        return reply;
      });
      final w = _make(client);
      await w.refreshCalls();
      expect(w.calls.map((c) => c.id), ['c1', 'c2']);
      reply = _json({'enabled': false, 'calls': _callsJson['calls']});
      await w.refreshCalls();
      expect(w.calls, isEmpty);
      reply = _json(_callsJson);
      await w.refreshCalls();
      expect(w.calls, hasLength(2));
      reply = _json({'error': 'not found'}, 404);
      await w.refreshCalls();
      expect(w.calls, isEmpty);
    });

    test('network trouble keeps the last list', () async {
      var fail = false;
      final client = MockClient((req) async {
        if (fail) throw http.ClientException('x');
        return _json(_callsJson);
      });
      final w = _make(client);
      await w.refreshCalls();
      fail = true;
      await w.refreshCalls();
      expect(w.calls, hasLength(2));
    });

    test('dismiss removes at once and posts to the kassa', () async {
      final posts = <String>[];
      final client = MockClient((req) async {
        if (req.method == 'POST') {
          posts.add(req.url.path);
          return _json({'ok': true});
        }
        return _json(_callsJson);
      });
      final w = _make(client);
      await w.refreshCalls();
      await w.dismissCall('c1');
      expect(w.calls.map((c) => c.id), ['c2']);
      expect(posts, ['/api/v1/cafe/calls/c1/dismiss']);
    });
  });

  testWidgets('banner shows the text and OK dismisses', (tester) async {
    var tapped = false;
    final call = GuestCallList.fromJson(_callsJson)!.calls.first;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: GuestCallBanner(call: call, onDismiss: () => tapped = true),
        ),
      ),
    );
    expect(find.text("Stol 5: hisob so'ralmoqda"), findsOneWidget);
    await tester.tap(find.text('OK'));
    expect(tapped, isTrue);
  });
}
