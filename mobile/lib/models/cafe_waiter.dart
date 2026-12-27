/// Waiter app ("Ofitsiant rejimi") models for the kassa's Wi-Fi server cafe API.
/// Contract: docs/superpowers/specs/2026-12-26-cafe-phase3-waiter-analytics.md. Parsing is tolerant: a
/// missing, null or oddly typed field falls back to a safe default and never crashes a screen.
library;

// ---------------------------------------------------------------- tolerant readers

int _int(Object? v) {
  if (v is num) return v.round();
  if (v is String) return num.tryParse(v.trim())?.round() ?? 0;
  return 0;
}

/// Ids may arrive as numbers; null stays ''.
String _str(Object? v) {
  if (v == null) return '';
  if (v is String) return v;
  if (v is num || v is bool) return v.toString();
  return '';
}

bool _bool(Object? v, {bool def = false}) {
  if (v is bool) return v;
  if (v is num) return v != 0;
  if (v is String) {
    final s = v.trim().toLowerCase();
    if (s == 'true' || s == '1') return true;
    if (s == 'false' || s == '0') return false;
  }
  return def;
}

List<Map<String, dynamic>> _maps(Object? v) => v is List
    ? [
        for (final e in v)
          if (e is Map) Map<String, dynamic>.from(e),
      ]
    : const [];

List<String> _strings(Object? v) => v is List
    ? [
        for (final e in v)
          if (_str(e).isNotEmpty) _str(e),
      ]
    : const [];

DateTime? _time(Object? v) {
  final s = _str(v).trim();
  if (s.isEmpty) return null;
  return DateTime.tryParse(s);
}

// ---------------------------------------------------------------- menu

class ModifierOption {
  const ModifierOption({
    required this.productId,
    required this.name,
    required this.price,
  });

  final String productId;
  final String name;
  final int price;

  factory ModifierOption.fromJson(Map<String, dynamic> j) => ModifierOption(
    productId: _str(j['product_id']),
    name: _str(j['name']),
    price: _int(j['price']),
  );

  Map<String, dynamic> toJson() => {
    'product_id': productId,
    'name': name,
    'price': price,
  };
}

class ModifierGroup {
  const ModifierGroup({
    required this.id,
    required this.name,
    required this.minSelect,
    required this.maxSelect,
    required this.options,
  });

  final String id;
  final String name;

  /// As sent by the kassa; use [minAllowed]/[maxAllowed] for validation.
  final int minSelect;
  final int maxSelect;
  final List<ModifierOption> options;

  /// Never more than there are options; 0 or less from the server = no upper limit.
  int get maxAllowed {
    final n = options.length;
    if (maxSelect <= 0 || maxSelect > n) return n;
    return maxSelect;
  }

  /// Never negative and never above [maxAllowed] (a broken group must not block the order forever).
  int get minAllowed {
    final m = minSelect < 0 ? 0 : minSelect;
    return m > maxAllowed ? maxAllowed : m;
  }

  /// Exactly one choice: shown as radio buttons.
  bool get isSingle => maxAllowed == 1;

  bool get isRequired => minAllowed > 0;

  /// Uzbek hint under the group name ("Majburiy, 1 ta", "3 tagacha").
  String get ruleLabel {
    final min = minAllowed;
    final max = maxAllowed;
    if (min > 0 && min == max) return 'Majburiy: $min ta tanlang';
    if (min > 0) return 'Kamida $min ta, ko\'pi bilan $max ta';
    if (max > 0 && max < options.length) return 'Ixtiyoriy, $max tagacha';
    return 'Ixtiyoriy';
  }

  /// Null when [count] selected options are allowed, else the Uzbek reason.
  String? validate(int count) {
    if (count < minAllowed) {
      return minAllowed == 1
          ? '"$name": bittasini tanlang'
          : '"$name": kamida $minAllowed ta tanlang';
    }
    if (count > maxAllowed) {
      return '"$name": ko\'pi bilan $maxAllowed ta tanlash mumkin';
    }
    return null;
  }

  factory ModifierGroup.fromJson(Map<String, dynamic> j) => ModifierGroup(
    id: _str(j['id']),
    name: _str(j['name']),
    minSelect: _int(j['min_select']),
    maxSelect: _int(j['max_select']),
    options: _maps(j['options'])
        .map(ModifierOption.fromJson)
        .where((o) => o.productId.isNotEmpty)
        .toList(),
  );
}

// ---------------------------------------------------------------- combos

/// One possible component of a combo slot (`combo_slots[].choices[]`). The default has surcharge 0.
class ComboChoice {
  const ComboChoice({
    required this.productId,
    required this.name,
    this.surcharge = 0,
    this.isDefault = false,
    this.available = true,
    this.stopLabel = '',
  });

  final String productId;
  final String name;

  /// Extra price per combo (so'm) when this swap is chosen; never negative.
  final int surcharge;
  final bool isDefault;
  final bool available;

  /// Stop-list label ("TUGADI") when the swap is stopped, '' otherwise.
  final String stopLabel;

  factory ComboChoice.fromJson(Map<String, dynamic> j) {
    final s = _int(j['surcharge']);
    return ComboChoice(
      productId: _str(j['product_id']).trim(),
      name: _str(j['name']).trim(),
      surcharge: s < 0 ? 0 : s,
      isDefault: _bool(j['is_default']),
      available: _bool(j['available'], def: true),
      stopLabel: _str(j['stop_label']).trim(),
    );
  }
}

/// A combo slot the waiter may swap (`combo_slots[]`): "Ichimlik" with Cola (default) / Fanta / Katta Cola (+3 000).
class ComboSlot {
  const ComboSlot({
    required this.slotNo,
    required this.name,
    required this.qty,
    required this.choices,
  });

  final int slotNo;
  final String name;
  final int qty;

  /// Index of the default is [defaultChoice]; the kassa sends it first.
  final List<ComboChoice> choices;

  /// More than one choice: the waiter can swap it.
  bool get swappable => choices.length > 1;

  ComboChoice? get defaultChoice {
    if (choices.isEmpty) return null;
    for (final c in choices) {
      if (c.isDefault) return c;
    }
    return choices.first;
  }

  /// Preselected in the sheet: the default when it can be sold; when the default is stopped, a sellable swap at no
  /// extra price (surcharge 0) — the price must never go up without the waiter choosing it; otherwise nothing (null):
  /// the waiter has to pick one before "Qo'shish" is enabled.
  ComboChoice? get initialChoice {
    final d = defaultChoice;
    if (d == null || d.available) return d;
    for (final c in choices) {
      if (c.available && c.surcharge == 0) return c;
    }
    return null;
  }

  ComboChoice? choiceById(String productId) {
    for (final c in choices) {
      if (c.productId == productId) return c;
    }
    return null;
  }

  factory ComboSlot.fromJson(Map<String, dynamic> j) {
    final q = _int(j['qty']);
    return ComboSlot(
      slotNo: _int(j['slot_no']),
      name: _str(j['name']).trim(),
      qty: q < 1 ? 1 : q,
      choices: _maps(j['choices'])
          .map(ComboChoice.fromJson)
          .where((c) => c.productId.isNotEmpty)
          .toList(),
    );
  }
}

/// The waiter's choice for one combo slot (kept on the draft line; `{slot_no, product_id}` goes to the kassa).
class ComboPick {
  const ComboPick({
    required this.slotNo,
    required this.productId,
    required this.name,
    this.surcharge = 0,
  });

  final int slotNo;
  final String productId;
  final String name;
  final int surcharge;

  factory ComboPick.of(ComboSlot slot, ComboChoice c) => ComboPick(
    slotNo: slot.slotNo,
    productId: c.productId,
    name: c.name,
    surcharge: c.surcharge,
  );

  /// The `combo_picks[]` entry of `POST /api/v1/cafe/orders`.
  Map<String, dynamic> toRequest() => {'slot_no': slotNo, 'product_id': productId};

  Map<String, dynamic> toJson() => {
    'slot_no': slotNo,
    'product_id': productId,
    'name': name,
    'surcharge': surcharge,
  };

  factory ComboPick.fromJson(Map<String, dynamic> j) {
    final s = _int(j['surcharge']);
    return ComboPick(
      slotNo: _int(j['slot_no']),
      productId: _str(j['product_id']),
      name: _str(j['name']),
      surcharge: s < 0 ? 0 : s,
    );
  }
}

/// Swappable [slots] that still need a choice: no valid, sellable selection and no [ComboSlot.initialChoice] (the
/// default is stopped and no free swap is on sale). The sheet keeps "Qo'shish" disabled while this is not empty.
List<ComboSlot> comboSlotsMissingChoice(List<ComboSlot> slots, Map<int, String> selected) => [
  for (final slot in slots)
    if (slot.swappable && !_hasValidChoice(slot, selected[slot.slotNo])) slot,
];

bool _hasValidChoice(ComboSlot slot, String? id) {
  final c = id == null ? null : slot.choiceById(id);
  if (c != null) return c.available;
  return slot.initialChoice != null;
}

/// Picks for the swappable [slots] from the sheet's selection (slot_no -> product id), sorted by slot. A slot
/// without a valid selection falls back to its [ComboSlot.initialChoice] (left out when there is none — the sheet
/// does not let that happen, see [comboSlotsMissingChoice]); slots that cannot be swapped are left out (the kassa
/// fills them with the default).
List<ComboPick> comboPicksFor(List<ComboSlot> slots, Map<int, String> selected) {
  final out = <ComboPick>[];
  for (final slot in slots) {
    if (!slot.swappable) continue;
    final id = selected[slot.slotNo];
    final c = (id == null ? null : slot.choiceById(id)) ?? slot.initialChoice;
    if (c != null) out.add(ComboPick.of(slot, c));
  }
  out.sort((a, b) => a.slotNo.compareTo(b.slotNo));
  return out;
}

class CafeMenuItem {
  const CafeMenuItem({
    required this.productId,
    required this.name,
    required this.price,
    required this.available,
    required this.modifierGroupIds,
    this.stopLabel = '',
    this.comboItems = const [],
    this.comboSlots = const [],
  });

  final String productId;
  final String name;
  final int price;
  final bool available;
  final List<String> modifierGroupIds;

  /// Stop-list label from the kassa ("TUGADI" = marked out by hand, "xomashyo tugadi" = recipe ingredients ran
  /// out); '' = not stopped (or an older kassa without the stop-list).
  final String stopLabel;

  bool get stopped => stopLabel.isNotEmpty;

  /// Combo: default component names ("Burger", "Fri x2"); empty for a plain dish or an older kassa.
  final List<String> comboItems;

  /// Combo slots as sent by the kassa (only when some slot is swappable; older kassas never send it).
  final List<ComboSlot> comboSlots;

  /// The slots the waiter can choose in (more than one option).
  List<ComboSlot> get swappableSlots => [
    for (final s in comboSlots)
      if (s.swappable) s,
  ];

  bool get hasComboChoices => comboSlots.any((s) => s.swappable);

  /// Tile text when the dish cannot be ordered.
  String get unavailableLabel => stopped ? stopLabel : 'Tugagan';

  factory CafeMenuItem.fromJson(Map<String, dynamic> j) => CafeMenuItem(
    productId: _str(j['product_id']),
    name: _str(j['name']),
    price: _int(j['price']),
    // Absent = available (an old kassa that does not send the flag still sells).
    available: _bool(j['available'], def: true),
    modifierGroupIds: _strings(j['modifier_group_ids']),
    stopLabel: _str(j['stop_label']).trim(),
    comboItems: _strings(j['combo_items']),
    comboSlots: _maps(j['combo_slots'])
        .map(ComboSlot.fromJson)
        .where((s) => s.choices.isNotEmpty)
        .toList(),
  );
}

class CafeCategory {
  const CafeCategory({required this.name, required this.items});

  final String name;
  final List<CafeMenuItem> items;

  factory CafeCategory.fromJson(Map<String, dynamic> j) {
    final name = _str(j['name']).trim();
    return CafeCategory(
      name: name.isEmpty ? 'Boshqa' : name,
      items: _maps(j['items'])
          .map(CafeMenuItem.fromJson)
          .where((i) => i.productId.isNotEmpty)
          .toList(),
    );
  }
}

class CafeMenu {
  const CafeMenu({required this.categories, required this.modifierGroups});

  static const empty = CafeMenu(categories: [], modifierGroups: {});

  final List<CafeCategory> categories;

  /// By group id.
  final Map<String, ModifierGroup> modifierGroups;

  bool get isEmpty => categories.every((c) => c.items.isEmpty);

  /// The item's groups in the item's order; unknown ids and groups without options are skipped.
  List<ModifierGroup> groupsFor(CafeMenuItem item) => [
    for (final id in item.modifierGroupIds)
      if (modifierGroups[id] != null && modifierGroups[id]!.options.isNotEmpty)
        modifierGroups[id]!,
  ];

  factory CafeMenu.fromJson(Map<String, dynamic> j) {
    final groups = <String, ModifierGroup>{};
    for (final g in _maps(j['modifier_groups']).map(ModifierGroup.fromJson)) {
      if (g.id.isNotEmpty) groups[g.id] = g;
    }
    return CafeMenu(
      categories: _maps(j['categories'])
          .map(CafeCategory.fromJson)
          .where((c) => c.items.isNotEmpty)
          .toList(),
      modifierGroups: groups,
    );
  }
}

/// First validation problem of a modifier selection (group id -> chosen option product ids), or null.
String? validateModifierSelection(
  List<ModifierGroup> groups,
  Map<String, Set<String>> selected,
) {
  for (final g in groups) {
    final err = g.validate(selected[g.id]?.length ?? 0);
    if (err != null) return err;
  }
  return null;
}

// ---------------------------------------------------------------- tables & orders

class CafeTable {
  const CafeTable({
    required this.id,
    required this.label,
    required this.zone,
    required this.seats,
    required this.openOrderId,
    required this.total,
    required this.openedAt,
    required this.waiter,
  });

  final String id;
  final String label;
  final String zone;
  final int seats;

  /// Null when the table is free.
  final String? openOrderId;
  final int total;
  final DateTime? openedAt;
  final String waiter;

  bool get isBusy => openOrderId != null;

  factory CafeTable.fromJson(Map<String, dynamic> j) {
    final id = _str(j['id']);
    final label = _str(j['label']).trim();
    final order = _str(j['open_order_id']).trim();
    return CafeTable(
      id: id,
      label: label.isEmpty ? id : label,
      zone: _str(j['zone']).trim(),
      seats: _int(j['seats']),
      openOrderId: order.isEmpty ? null : order,
      total: _int(j['total']),
      openedAt: _time(j['opened_at']),
      waiter: _str(j['waiter']).trim(),
    );
  }

  /// `{"tables":[...]}` or a bare list.
  static List<CafeTable> listFromJson(Object? decoded) {
    final raw = decoded is Map ? decoded['tables'] : decoded;
    return _maps(raw).map(CafeTable.fromJson).where((t) => t.id.isNotEmpty).toList();
  }
}

class OrderLine {
  const OrderLine({
    required this.id,
    required this.productId,
    required this.name,
    required this.qty,
    required this.price,
    required this.note,
    required this.kitchenSentQty,
    required this.isModifier,
    this.comboItems = const [],
  });

  final String id;
  final String productId;
  final String name;
  final int qty;
  final int price;
  final String note;
  final int kitchenSentQty;

  /// A modifier line shown indented under its dish.
  final bool isModifier;

  /// Combo line with chosen parts: their names ("Burger", "Fanta x2"); empty otherwise / older kassa.
  final List<String> comboItems;

  bool get sentToKitchen => qty > 0 && kitchenSentQty >= qty;
  int get lineTotal => qty * price;

  factory OrderLine.fromJson(Map<String, dynamic> j) => OrderLine(
    id: _str(j['id']),
    productId: _str(j['product_id']),
    name: _str(j['name']),
    qty: _int(j['qty']),
    price: _int(j['price']),
    note: _str(j['note']).trim(),
    kitchenSentQty: _int(j['kitchen_sent_qty']),
    isModifier: _bool(j['is_modifier']),
    comboItems: _strings(j['combo_items']),
  );
}

class OpenOrder {
  const OpenOrder({
    required this.id,
    required this.tableId,
    required this.tableLabel,
    required this.waiter,
    required this.guests,
    required this.note,
    required this.openedAt,
    required this.total,
    required this.lines,
    this.kitchen = '',
  });

  final String id;
  final String tableId;
  final String tableLabel;
  final String waiter;
  final int guests;
  final String note;
  final DateTime? openedAt;
  final int total;
  final List<OrderLine> lines;

  /// Only in the POST answer: `printed`, `failed`, `skipped` ('' otherwise).
  final String kitchen;

  bool get kitchenFailed => kitchen == 'failed';

  factory OpenOrder.fromJson(Map<String, dynamic> j) {
    final lines = _maps(j['lines']).map(OrderLine.fromJson).toList();
    final total = j['total'] is num || j['total'] is String
        ? _int(j['total'])
        : lines.fold<int>(0, (s, l) => s + l.lineTotal);
    return OpenOrder(
      id: _str(j['id']),
      tableId: _str(j['table_id']),
      tableLabel: _str(j['table_label']).trim(),
      waiter: _str(j['waiter']).trim(),
      guests: _int(j['guests']),
      note: _str(j['note']).trim(),
      openedAt: _time(j['opened_at']),
      total: total,
      lines: lines,
      kitchen: _str(j['kitchen']).trim().toLowerCase(),
    );
  }
}

// ---------------------------------------------------------------- draft (phone side)

/// Quick note chips offered for a dish.
const List<String> kWaiterNoteChips = ['piyozsiz', 'achchiq', 'sousiz'];

/// One not-yet-sent dish in the waiter's cart.
class DraftLine {
  const DraftLine({
    required this.key,
    required this.productId,
    required this.name,
    required this.basePrice,
    required this.qty,
    this.note = '',
    this.modifiers = const [],
    this.comboPicks = const [],
  });

  /// Local id (to edit / remove this line).
  final String key;
  final String productId;
  final String name;
  final int basePrice;
  final int qty;
  final String note;
  final List<ModifierOption> modifiers;

  /// Combo swaps the waiter chose (empty = default components / not a combo).
  final List<ComboPick> comboPicks;

  int get unitPrice =>
      basePrice +
      modifiers.fold<int>(0, (s, m) => s + m.price) +
      comboPicks.fold<int>(0, (s, p) => s + p.surcharge);
  int get lineTotal => unitPrice * qty;

  /// Same dish, same modifiers, same combo picks and same note: adding it again only raises the quantity.
  bool sameDishAs(DraftLine o) {
    if (productId != o.productId || note.trim() != o.note.trim()) return false;
    final a = modifiers.map((m) => m.productId).toList()..sort();
    final b = o.modifiers.map((m) => m.productId).toList()..sort();
    if (a.join('|') != b.join('|')) return false;
    return _picksKey(comboPicks) == _picksKey(o.comboPicks);
  }

  static String _picksKey(List<ComboPick> picks) =>
      (picks.map((p) => '${p.slotNo}:${p.productId}').toList()..sort()).join('|');

  DraftLine copyWith({int? qty, String? note}) => DraftLine(
    key: key,
    productId: productId,
    name: name,
    basePrice: basePrice,
    qty: qty ?? this.qty,
    note: note ?? this.note,
    modifiers: modifiers,
    comboPicks: comboPicks,
  );

  /// The `lines[]` entry of `POST /api/v1/cafe/orders`.
  Map<String, dynamic> toRequestLine() => {
    'product_id': productId,
    'qty': qty,
    'note': note.trim(),
    'modifier_product_ids': [for (final m in modifiers) m.productId],
    // Only when chosen: a plain dish keeps the old shape (older kassas ignore unknown fields anyway).
    if (comboPicks.isNotEmpty) 'combo_picks': [for (final p in comboPicks) p.toRequest()],
  };

  Map<String, dynamic> toJson() => {
    'key': key,
    'product_id': productId,
    'name': name,
    'base_price': basePrice,
    'qty': qty,
    'note': note,
    'modifiers': [for (final m in modifiers) m.toJson()],
    if (comboPicks.isNotEmpty) 'combo_picks': [for (final p in comboPicks) p.toJson()],
  };

  factory DraftLine.fromJson(Map<String, dynamic> j) => DraftLine(
    key: _str(j['key']),
    productId: _str(j['product_id']),
    name: _str(j['name']),
    basePrice: _int(j['base_price']),
    qty: _int(j['qty']),
    note: _str(j['note']),
    modifiers: _maps(j['modifiers']).map(ModifierOption.fromJson).toList(),
    comboPicks: _maps(j['combo_picks'])
        .map(ComboPick.fromJson)
        .where((p) => p.productId.isNotEmpty)
        .toList(),
  );
}

/// Body of `POST /api/v1/cafe/orders`. Lines with a quantity below 1 are left out.
Map<String, dynamic> buildOrderRequest({
  required String clientRequestId,
  required String tableId,
  required String waiter,
  required int guests,
  required List<DraftLine> lines,
  String note = '',
  bool sendToKitchen = true,
}) => {
  'client_request_id': clientRequestId,
  'table_id': tableId,
  'waiter': waiter.trim(),
  'guests': guests < 0 ? 0 : guests,
  'note': note.trim(),
  'lines': [
    for (final l in lines)
      if (l.qty > 0) l.toRequestLine(),
  ],
  'send_to_kitchen': sendToKitchen,
};

/// A POST that has not been confirmed by the kassa yet. Kept (and persisted) until the kassa answers, so
/// a retry reuses the same `client_request_id` and the kassa never adds the dishes twice.
class PendingWaiterOrder {
  const PendingWaiterOrder({
    required this.clientRequestId,
    required this.tableId,
    required this.tableLabel,
    required this.body,
    required this.lines,
    this.shop = '',
  });

  final String clientRequestId;
  final String tableId;
  final String tableLabel;

  /// The exact body that is (re)sent.
  final Map<String, dynamic> body;

  /// For showing what is waiting.
  final List<DraftLine> lines;

  /// Shop tag of the pairing it was made under (a different shop never receives it).
  final String shop;

  int get total => lines.fold<int>(0, (s, l) => s + l.lineTotal);

  Map<String, dynamic> toJson() => {
    'client_request_id': clientRequestId,
    'table_id': tableId,
    'table_label': tableLabel,
    'body': body,
    'lines': [for (final l in lines) l.toJson()],
    'shop': shop,
  };

  /// Null when the stored value is unusable.
  static PendingWaiterOrder? fromJson(Object? j) {
    if (j is! Map) return null;
    final m = Map<String, dynamic>.from(j);
    final id = _str(m['client_request_id']);
    final body = m['body'];
    if (id.isEmpty || body is! Map) return null;
    final b = Map<String, dynamic>.from(body);
    if (_str(b['client_request_id']) != id) return null;
    return PendingWaiterOrder(
      clientRequestId: id,
      tableId: _str(m['table_id']),
      tableLabel: _str(m['table_label']),
      body: b,
      lines: _maps(m['lines']).map(DraftLine.fromJson).toList(),
      shop: _str(m['shop']),
    );
  }
}
