/// Guest calls from table QR cards (cafe module `qr_call`): "Ofitsiantni chaqirish" / "Hisobni so'rash", as the
/// kassa's Wi-Fi server lists them (`GET /api/v1/cafe/calls`, desktop `sync/local_http/cafe_calls.rs`). Spec:
/// docs/superpowers/specs/2026-12-27-cafe-qr-call.md.
class GuestCall {
  const GuestCall({
    required this.id,
    required this.tableId,
    required this.tableLabel,
    required this.kind,
    required this.text,
    required this.createdAt,
  });

  final String id;

  /// The kassa's table id ('' when the kassa could not match the card to a table).
  final String tableId;
  final String tableLabel;

  /// `waiter` or `bill`.
  final String kind;

  /// Ready text from the kassa ("Stol 5: hisob so'ralmoqda").
  final String text;
  final DateTime? createdAt;

  bool get isBill => kind == 'bill';

  /// Text to show: the kassa's, or built here for an empty one.
  String get title {
    if (text.trim().isNotEmpty) return text.trim();
    final what = isBill ? "hisob so'ralmoqda" : 'ofitsiant chaqirilmoqda';
    final label = tableLabel.trim();
    return label.isEmpty ? 'Stol: $what' : 'Stol $label: $what';
  }

  /// "hozirgina" / "3 daq oldin" ('' without a time).
  String ageText(DateTime now) {
    final t = createdAt;
    if (t == null) return '';
    final mins = now.difference(t).inMinutes;
    return mins <= 0 ? 'hozirgina' : '$mins daq oldin';
  }

  static String _s(Object? v) => v is String ? v : (v == null ? '' : v.toString());

  /// null for an entry without an id.
  static GuestCall? fromJson(Object? json) {
    if (json is! Map) return null;
    final id = _s(json['id']).trim();
    if (id.isEmpty) return null;
    return GuestCall(
      id: id,
      tableId: _s(json['table_id']),
      tableLabel: _s(json['table_label']),
      kind: _s(json['kind']) == 'bill' ? 'bill' : 'waiter',
      text: _s(json['text']),
      createdAt: DateTime.tryParse(_s(json['created_at'])),
    );
  }
}

/// `{"enabled": bool, "calls": [...]}`.
class GuestCallList {
  const GuestCallList({required this.enabled, required this.calls});

  static const empty = GuestCallList(enabled: false, calls: []);

  final bool enabled;
  final List<GuestCall> calls;

  /// null for an unreadable body; bad entries are skipped.
  static GuestCallList? fromJson(Object? json) {
    if (json is! Map) return null;
    final raw = json['calls'];
    final calls = <GuestCall>[
      if (raw is List)
        for (final c in raw)
          if (GuestCall.fromJson(c) case final GuestCall call) call,
    ];
    return GuestCallList(enabled: json['enabled'] == true, calls: calls);
  }
}
