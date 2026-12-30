import 'dart:convert';

import '../../models/sync_event.dart';
import 'sync_logic.dart';

// Server restore support (docs/SYNC_PROTOCOL.md "Server restore: data epoch"): the cloud reports a
// `data_epoch`; after a backup restore it changes and the phone pushes its recently accepted events again.
// The server is idempotent by event id, so events it still has change nothing.

/// Accepted events older than this (by acknowledgement time) are not kept for a re-push.
const Duration kEpochArchiveMaxAge = Duration(days: 30);

/// At most this many accepted events are kept; the oldest go first.
const int kEpochArchiveMaxEntries = 3000;

/// An event the cloud accepted, kept so it can be pushed again after a server restore.
class ArchivedEvent {
  const ArchivedEvent({required this.event, required this.ackedAt});

  final PendingOutboxEvent event;

  /// When the server acknowledged it (UTC).
  final DateTime ackedAt;
}

/// The persisted archive and the shop tag it belongs to (same tag as the outbox), under ONE key.
class EventArchive {
  const EventArchive({
    this.shop = '',
    this.entries = const [],
    this.skipped = 0,
  });

  /// Identity tag of the shop the events were accepted for ('' = unknown).
  final String shop;

  /// Oldest first.
  final List<ArchivedEvent> entries;

  /// Entries (or the whole blob) that could not be read and were left out.
  final int skipped;
}

/// Serialises the archive as `{"v":1,"shop":"...","entries":[{"acked_at":"...","event":{...}}]}`.
String encodeArchive(String shop, List<ArchivedEvent> entries) => jsonEncode({
  'v': 1,
  'shop': shop,
  'entries': [
    for (final e in entries)
      {
        'acked_at': e.ackedAt.toUtc().toIso8601String(),
        'event': e.event.toJson(),
      },
  ],
});

/// Reads [encodeArchive] output. A bad entry is skipped and counted, a bad blob gives an empty archive;
/// never fatal.
EventArchive decodeArchive(String? raw) {
  if (raw == null || raw.isEmpty) return const EventArchive();
  final Object? decoded;
  try {
    decoded = jsonDecode(raw);
  } catch (_) {
    return const EventArchive(skipped: 1);
  }
  if (decoded is! Map || decoded['entries'] is! List) {
    return const EventArchive(skipped: 1);
  }
  final shop = (decoded['shop'] ?? '').toString();
  final out = <ArchivedEvent>[];
  var skipped = 0;
  for (final e in decoded['entries'] as List) {
    try {
      if (e is! Map || e['event'] is! Map<String, dynamic>) {
        throw const FormatException('entry');
      }
      final ackedAt = DateTime.parse(e['acked_at'].toString()).toUtc();
      final ev = PendingOutboxEvent.fromJson(
        e['event'] as Map<String, dynamic>,
      );
      if (ev.id.isEmpty) throw const FormatException('id');
      out.add(ArchivedEvent(event: ev, ackedAt: ackedAt));
    } catch (_) {
      skipped++;
    }
  }
  return EventArchive(shop: shop, entries: out, skipped: skipped);
}

/// Drops entries acknowledged more than [maxAge] before [now], then the oldest beyond [maxEntries].
List<ArchivedEvent> pruneArchive(
  List<ArchivedEvent> entries,
  DateTime now, {
  Duration maxAge = kEpochArchiveMaxAge,
  int maxEntries = kEpochArchiveMaxEntries,
}) {
  final cutoff = now.toUtc().subtract(maxAge);
  // Entries are appended in acknowledgement order, so the list is already oldest first.
  final fresh = entries.where((e) => !e.ackedAt.isBefore(cutoff)).toList();
  if (fresh.length <= maxEntries) return fresh;
  return fresh.sublist(fresh.length - maxEntries);
}

/// Adds the [accepted] events (acknowledged at [now]) and prunes. An id already archived keeps its
/// first acknowledgement time, so a re-push never extends an event's life.
List<ArchivedEvent> archiveAccepted(
  List<ArchivedEvent> archive,
  Iterable<PendingOutboxEvent> accepted,
  DateTime now,
) {
  final known = {for (final e in archive) e.event.id};
  final added = <ArchivedEvent>[];
  for (final ev in accepted) {
    if (ev.id.isEmpty || !known.add(ev.id)) continue;
    added.add(ArchivedEvent(event: ev, ackedAt: now.toUtc()));
  }
  if (added.isEmpty) return pruneArchive(archive, now);
  return pruneArchive([...archive, ...added], now);
}

/// Outcome of [applyEpoch].
class EpochDecision {
  const EpochDecision({
    required this.outbox,
    required this.epochToStore,
    required this.repushed,
  });

  final List<PendingOutboxEvent> outbox;

  /// The epoch to persist (unchanged when nothing new was learned).
  final String epochToStore;

  /// Archived events put back into the outbox.
  final int repushed;
}

/// Decides what a reported [newEpoch] means. Only the cloud route counts (the LAN route talks to a desktop
/// kassa, not to the restored server). No epoch: nothing. First epoch ever: only stored. Same: nothing.
/// Different: the [archive] events go back to the FRONT of the [outbox] (oldest first, ids already queued
/// are skipped) so the normal push loop sends them again.
EpochDecision applyEpoch({
  required String storedEpoch,
  required String newEpoch,
  required List<PendingOutboxEvent> outbox,
  required List<ArchivedEvent> archive,
  SyncRoute route = SyncRoute.cloud,
}) {
  final stored = storedEpoch.trim();
  final seen = newEpoch.trim();
  if (route != SyncRoute.cloud || seen.isEmpty || seen == stored) {
    return EpochDecision(outbox: outbox, epochToStore: stored, repushed: 0);
  }
  if (stored.isEmpty) {
    return EpochDecision(outbox: outbox, epochToStore: seen, repushed: 0);
  }
  final queued = {for (final e in outbox) e.id};
  final again = <PendingOutboxEvent>[];
  for (final a in archive) {
    if (queued.add(a.event.id)) again.add(a.event);
  }
  return EpochDecision(
    outbox: [...again, ...outbox],
    epochToStore: seen,
    repushed: again.length,
  );
}

/// The last epoch seen from the cloud server [host] ('' when none or it was seen from another server).
String storedEpochFor(String? raw, String host) {
  if (raw == null || raw.isEmpty) return '';
  try {
    final j = jsonDecode(raw);
    if (j is! Map) return '';
    if ((j['host'] ?? '').toString().toLowerCase() != host.toLowerCase()) {
      return '';
    }
    return (j['epoch'] ?? '').toString().trim();
  } catch (_) {
    return '';
  }
}

/// Serialises the last seen epoch together with the cloud host it came from.
String encodeStoredEpoch(String host, String epoch) =>
    jsonEncode({'v': 1, 'host': host.toLowerCase(), 'epoch': epoch.trim()});

/// Short, non-alarming note shown after a re-push.
String epochRepushMessage(int n) =>
    'Server tiklangan: $n ta amal qayta yuborildi';
