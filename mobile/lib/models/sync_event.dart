/// Idempotent offline sync mutation event pushed to Desktop POS (`POST /api/v1/sync/push`).
class PendingOutboxEvent {
  const PendingOutboxEvent({
    required this.id,
    required this.eventType,
    required this.entityId,
    required this.payload,
    required this.createdAt,
  });

  final String id;
  final String eventType;
  final String entityId;
  final Map<String, dynamic> payload;
  final String createdAt;

  factory PendingOutboxEvent.fromJson(Map<String, dynamic> json) {
    return PendingOutboxEvent(
      id: (json['id'] ?? '').toString(),
      eventType: (json['event_type'] ?? '').toString(),
      entityId: (json['entity_id'] ?? '').toString(),
      payload: Map<String, dynamic>.from(
        json['payload'] as Map? ?? const <String, dynamic>{},
      ),
      createdAt: (json['created_at'] ?? '').toString(),
    );
  }

  Map<String, dynamic> toJson() {
    return {
      'id': id,
      'event_type': eventType,
      'entity_id': entityId,
      'payload': payload,
      'created_at': createdAt,
    };
  }
}

/// An event the server explicitly rejected (`rejected_ids`). It leaves the outbox so it cannot block the
/// queue forever; only this light record (no payload) is kept so the user can see how many failed.
class FailedSyncEvent {
  const FailedSyncEvent({
    required this.id,
    required this.eventType,
    required this.entityId,
    required this.failedAt,
  });

  final String id;
  final String eventType;
  final String entityId;
  final String failedAt;

  factory FailedSyncEvent.fromJson(Map<String, dynamic> j) => FailedSyncEvent(
    id: (j['id'] ?? '').toString(),
    eventType: (j['event_type'] ?? '').toString(),
    entityId: (j['entity_id'] ?? '').toString(),
    failedAt: (j['failed_at'] ?? '').toString(),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'event_type': eventType,
    'entity_id': entityId,
    'failed_at': failedAt,
  };
}
