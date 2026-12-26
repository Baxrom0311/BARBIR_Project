import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/models/sync_event.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

PendingOutboxEvent _event(String id) => PendingOutboxEvent(
  id: id,
  eventType: 'writeoff',
  entityId: id,
  payload: const {},
  createdAt: '2026-12-07T00:00:00Z',
);

Future<List<String>> _push(String body, {int status = 200}) {
  final api = BariBizApiClient(
    baseUrl: 'http://192.168.1.5:8080',
    syncToken: 't',
    deviceId: 'd',
    client: MockClient((_) async => http.Response(body, status)),
  );
  return api.pushSyncEvents([_event('a'), _event('b'), _event('c')]);
}

void main() {
  test('pushSyncEvents: only ids listed in accepted_ids count', () async {
    expect(await _push('{"status":"ok","accepted_ids":["a","c"]}'), ['a', 'c']);
    expect(await _push('{"accepted_ids":["a","zzz"]}'), ['a']);
    expect(await _push('{"accepted_ids":["a","b"],"rejected_ids":["b"]}'), [
      'a',
    ]);
  });

  test('pushSyncEvents: empty or non-JSON 200 accepts nothing', () async {
    for (final body in [
      '',
      'OK',
      '<html>captive portal</html>',
      '[]',
      '{}',
      '{"status":"ok"}',
      '{"accepted_ids":null}',
      '{"accepted_ids":"a"}',
    ]) {
      expect(await _push(body), isEmpty, reason: body);
    }
  });

  test('pushSyncEvents: non-200 throws', () async {
    await expectLater(
      _push('{"accepted_ids":["a"]}', status: 500),
      throwsException,
    );
  });
}
