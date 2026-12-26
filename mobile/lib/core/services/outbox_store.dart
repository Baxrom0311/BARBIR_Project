import 'dart:convert';

import '../../models/sync_event.dart';

/// The persisted outbox: the queued events and the shop tag they belong to, stored under ONE key so the
/// two can never disagree after a crash.
class OutboxSnapshot {
  const OutboxSnapshot({
    this.shop = '',
    this.events = const [],
    this.skipped = 0,
  });

  /// Identity tag of the shop the events were written for ('' = unknown / not tagged yet).
  final String shop;
  final List<PendingOutboxEvent> events;

  /// Entries (or the whole blob) that could not be read and were left out.
  final int skipped;
}

/// Serialises the queue as `{"v":2,"shop":"...","events":[...]}`.
String encodeOutbox(String shop, List<PendingOutboxEvent> events) => jsonEncode({
  'v': 2,
  'shop': shop,
  'events': events.map((e) => e.toJson()).toList(),
});

/// Reads both formats: the current object, and the legacy plain JSON list (then [legacyShop], the value of
/// the old separate shop key, is used as the tag). A bad entry is skipped and counted, never fatal.
OutboxSnapshot decodeOutbox(String? raw, {String legacyShop = ''}) {
  if (raw == null || raw.isEmpty) return OutboxSnapshot(shop: legacyShop);
  final Object? decoded;
  try {
    decoded = jsonDecode(raw);
  } catch (_) {
    return OutboxSnapshot(shop: legacyShop, skipped: 1);
  }
  final List<dynamic> list;
  var shop = legacyShop;
  if (decoded is List) {
    list = decoded;
  } else if (decoded is Map && decoded['events'] is List) {
    list = decoded['events'] as List;
    shop = (decoded['shop'] ?? '').toString();
  } else {
    return OutboxSnapshot(shop: legacyShop, skipped: 1);
  }
  final out = <PendingOutboxEvent>[];
  var skipped = 0;
  for (final e in list) {
    try {
      if (e is! Map<String, dynamic>) throw const FormatException('entry');
      final ev = PendingOutboxEvent.fromJson(e);
      if (ev.id.isEmpty) continue;
      out.add(ev);
    } catch (_) {
      skipped++;
    }
  }
  return OutboxSnapshot(shop: shop, events: out, skipped: skipped);
}
