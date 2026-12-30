import 'dart:convert';

import 'package:baribiz_mobile/core/services/api_client.dart';
import 'package:baribiz_mobile/core/services/epoch_logic.dart';
import 'package:baribiz_mobile/core/services/sync_logic.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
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
  payload: const {'qty': 1},
  createdAt: '2026-12-16T00:00:00Z',
);

ArchivedEvent _arch(String id, DateTime at) =>
    ArchivedEvent(event: _ev(id), ackedAt: at);

final _now = DateTime.utc(2026, 12, 30, 12);

/// Fake cloud: /health and push replies carry [epoch] (none when null).
class _Cloud {
  String? epoch;
  final pushed = <List<String>>[];

  Future<http.Response> handle(http.Request r) async {
    if (r.url.path == '/health') {
      return http.Response(
        jsonEncode({'status': 'ok', if (epoch != null) 'data_epoch': epoch}),
        200,
      );
    }
    if (r.url.path == '/api/v1/sync/push') {
      final body = jsonDecode(r.body) as Map<String, dynamic>;
      final ids = (body['events'] as List)
          .map((e) => (e as Map)['id'].toString())
          .toList();
      pushed.add(ids);
      return http.Response(
        jsonEncode({
          'accepted_ids': ids,
          'processed': ids.length,
          if (epoch != null) 'data_epoch': epoch,
        }),
        200,
      );
    }
    return http.Response('[]', 200);
  }
}

Future<AppController> _controller(_Cloud s) async {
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
  group('applyEpoch', () {
    final archive = [_arch('a', _now), _arch('b', _now)];

    test('first epoch is only stored, nothing re-pushed', () {
      final d = applyEpoch(
        storedEpoch: '',
        newEpoch: 'e1',
        outbox: [_ev('x')],
        archive: archive,
      );
      expect(d.epochToStore, 'e1');
      expect(d.repushed, 0);
      expect(d.outbox.map((e) => e.id), ['x']);
    });

    test('same epoch or no epoch is a no-op', () {
      for (final seen in ['e1', ' e1 ', '']) {
        final d = applyEpoch(
          storedEpoch: 'e1',
          newEpoch: seen,
          outbox: [_ev('x')],
          archive: archive,
        );
        expect(d.epochToStore, 'e1', reason: seen);
        expect(d.repushed, 0, reason: seen);
        expect(d.outbox.map((e) => e.id), ['x'], reason: seen);
      }
    });

    test('changed epoch puts the archive in front, without duplicates', () {
      final d = applyEpoch(
        storedEpoch: 'e1',
        newEpoch: 'e2',
        outbox: [_ev('b'), _ev('x')],
        archive: [...archive, _arch('a', _now)],
      );
      expect(d.epochToStore, 'e2');
      expect(d.repushed, 1);
      expect(d.outbox.map((e) => e.id), ['a', 'b', 'x']);
    });

    test('the LAN route never re-pushes nor stores', () {
      final d = applyEpoch(
        storedEpoch: 'e1',
        newEpoch: 'e2',
        outbox: const [],
        archive: archive,
        route: SyncRoute.lan,
      );
      expect(d.epochToStore, 'e1');
      expect(d.repushed, 0);
      expect(d.outbox, isEmpty);
    });
  });

  group('archive', () {
    test(
      'prune drops entries older than 30 days, then the oldest over the cap',
      () {
        final entries = [
          _arch('old', _now.subtract(const Duration(days: 31))),
          _arch('edge', _now.subtract(const Duration(days: 30))),
          _arch('new', _now),
        ];
        expect(pruneArchive(entries, _now).map((e) => e.event.id), [
          'edge',
          'new',
        ]);
        final many = [
          for (var i = 0; i < 10; i++)
            _arch('e$i', _now.subtract(Duration(minutes: 10 - i))),
        ];
        expect(pruneArchive(many, _now, maxEntries: 3).map((e) => e.event.id), [
          'e7',
          'e8',
          'e9',
        ]);
        expect(
          pruneArchive([
            for (var i = 0; i < kEpochArchiveMaxEntries + 5; i++)
              _arch('e$i', _now),
          ], _now).length,
          kEpochArchiveMaxEntries,
        );
      },
    );

    test('archiveAccepted keeps the first ack time of a known id', () {
      final first = _now.subtract(const Duration(days: 2));
      final out = archiveAccepted(
        [_arch('a', first)],
        [_ev('a'), _ev('b')],
        _now,
      );
      expect(out.map((e) => e.event.id), ['a', 'b']);
      expect(out.first.ackedAt, first);
    });

    test(
      'encode/decode round trip; a bad entry is skipped, a bad blob is empty',
      () {
        final raw = encodeArchive('s:shop1', [_arch('a', _now)]);
        final back = decodeArchive(raw);
        expect(back.shop, 's:shop1');
        expect(back.entries.single.event.id, 'a');
        expect(back.entries.single.event.payload, {'qty': 1});
        expect(back.entries.single.ackedAt, _now);
        expect(back.skipped, 0);

        final blob = jsonDecode(raw) as Map<String, dynamic>;
        (blob['entries'] as List).addAll([
          'junk',
          {'acked_at': 'not-a-date', 'event': _ev('b').toJson()},
          {'acked_at': _now.toIso8601String(), 'event': 7},
          {
            'acked_at': _now.toIso8601String(),
            'event': {'id': ''},
          },
        ]);
        final partial = decodeArchive(jsonEncode(blob));
        expect(partial.entries.map((e) => e.event.id), ['a']);
        expect(partial.skipped, 4);

        expect(decodeArchive('{oops').entries, isEmpty);
        expect(decodeArchive('{oops').skipped, 1);
        expect(decodeArchive('[1,2]').skipped, 1);
        expect(decodeArchive(null).entries, isEmpty);
        expect(decodeArchive('').skipped, 0);
      },
    );

    test('stored epoch belongs to one cloud host', () {
      final raw = encodeStoredEpoch('Pos.Example.uz', 'e1');
      expect(storedEpochFor(raw, 'pos.example.uz'), 'e1');
      expect(storedEpochFor(raw, 'other.uz'), '');
      expect(storedEpochFor('{bad', 'pos.example.uz'), '');
      expect(storedEpochFor(null, 'pos.example.uz'), '');
    });
  });

  group('api', () {
    test('data_epoch from the body, else the X-Data-Epoch header', () {
      expect(dataEpochOf({'data_epoch': ' e1 '}, const {}), 'e1');
      expect(dataEpochOf({}, const {'x-data-epoch': 'e2'}), 'e2');
      expect(dataEpochOf(null, const {}), '');
    });

    test('health and push parse the epoch', () async {
      final s = _Cloud()..epoch = 'e9';
      final api = BariBizApiClient(
        baseUrl: 'https://pos.example.uz/',
        syncToken: 'bz1.abc.def',
        deviceId: 'mob-test-1',
        client: MockClient(s.handle),
      );
      expect((await api.checkHealth()).dataEpoch, 'e9');
      expect((await api.pushSyncResult([_ev('a')])).dataEpoch, 'e9');
      s.epoch = null;
      expect((await api.checkHealth()).dataEpoch, '');
    });
  });

  group('controller', () {
    test('a restored cloud gets the accepted events again, once', () async {
      final s = _Cloud()..epoch = 'e1';
      final c = await _controller(s);
      c.outbox = [_ev('a'), _ev('b')];
      expect(await c.syncAll(), isTrue);
      expect(c.outbox, isEmpty);
      expect(c.eventArchive.map((e) => e.event.id), ['a', 'b']);
      expect(s.pushed, [
        ['a', 'b'],
      ]);

      // Same epoch: nothing is sent again.
      expect(await c.syncAll(), isTrue);
      expect(s.pushed, hasLength(1));

      // Restore: epoch rotated, the archive goes out again (ahead of new work).
      s.epoch = 'e2';
      c.outbox = [_ev('c')];
      expect(await c.syncAll(), isTrue);
      expect(s.pushed.last, ['a', 'b', 'c']);
      expect(c.outbox, isEmpty);
      expect(c.lastError, epochRepushMessage(2));
      expect(c.eventArchive.map((e) => e.event.id), ['a', 'b', 'c']);

      // Archive persisted with the shop tag of the outbox.
      final prefs = await SharedPreferences.getInstance();
      final stored = decodeArchive(prefs.getString('baribiz_event_archive'));
      expect(stored.shop, c.currentShopId);
      expect(stored.entries, hasLength(3));
    });

    test('clearing the queue forgets the archive and the epoch', () async {
      final s = _Cloud()..epoch = 'e1';
      final c = await _controller(s);
      c.outbox = [_ev('a')];
      expect(await c.syncAll(), isTrue);
      expect(c.eventArchive, isNotEmpty);
      await c.discardOutbox();
      expect(c.eventArchive, isEmpty);
      final prefs = await SharedPreferences.getInstance();
      expect(prefs.getString('baribiz_data_epoch'), isNull);

      // The next epoch is a "first" one again: nothing re-pushed.
      s.epoch = 'e2';
      expect(await c.syncAll(), isTrue);
      expect(s.pushed, hasLength(1));
    });
  });
}
