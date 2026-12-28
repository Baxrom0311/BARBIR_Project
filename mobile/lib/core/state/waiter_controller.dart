import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../models/cafe_waiter.dart';
import '../../models/guest_call.dart';
import '../services/waiter_api.dart';
import '../utils/uuid_v7.dart';

const _kWaiterPending = 'baribiz_waiter_pending_order';

/// State of the "Ofitsiant" tab: tables (polled while visible), the menu, the open order of the chosen
/// table, the waiter's cart (draft) and the idempotent "Oshxonaga yuborish".
///
/// Idempotency: pressing send stores a [PendingWaiterOrder] (with a fresh UUID v7 `client_request_id`)
/// BEFORE the POST. Until the kassa answers OK the same body with the same id is re-sent on every retry,
/// even after an app restart, and the cart is locked so it cannot drift from what may already be on the
/// kassa. A definite refusal (409/422/404) releases the lock so the waiter can fix the cart.
class WaiterController extends ChangeNotifier {
  WaiterController({
    required WaiterApi? Function() api,
    required String Function() waiterName,
    String Function()? shopTag,
    this.pollInterval = const Duration(seconds: 5),
    String Function()? newRequestId,
  }) : _api = api,
       _waiterName = waiterName,
       _shopTag = shopTag ?? (() => ''),
       _newRequestId = newRequestId ?? (() => generateUuidV7());

  final WaiterApi? Function() _api;
  final String Function() _waiterName;
  final String Function() _shopTag;
  final String Function() _newRequestId;
  final Duration pollInterval;

  SharedPreferences? _prefs;
  bool _disposed = false;

  // ------------------------------------------------------------ state

  CafeMenu menu = CafeMenu.empty;
  bool menuLoading = false;
  String? menuError;

  List<CafeTable> tables = [];
  bool tablesLoading = false;
  String? tablesError;
  WaiterError? tablesErrorKind;
  DateTime? tablesUpdatedAt;

  /// Guest calls from table QR cards (module `qr_call`), oldest first; refreshed with the tables.
  List<GuestCall> calls = [];

  /// Table whose order screen is open (null = only the grid is shown).
  String? currentTableId;
  OpenOrder? order;
  bool orderLoading = false;
  String? orderError;

  /// The cart belongs to this table.
  String? draftTableId;
  List<DraftLine> draft = [];
  int guests = 1;

  PendingWaiterOrder? pending;
  bool sending = false;
  String? sendError;

  /// No kassa Wi-Fi address: waiter mode cannot work (cloud-only pairing).
  bool get notPaired => _api() == null;

  /// While a send is unconfirmed the cart cannot change.
  bool get draftLocked => pending != null;

  int get draftCount => draft.fold<int>(0, (s, l) => s + l.qty);
  int get draftTotal => draft.fold<int>(0, (s, l) => s + l.lineTotal);

  CafeTable? tableById(String? id) {
    if (id == null) return null;
    for (final t in tables) {
      if (t.id == id) return t;
    }
    return null;
  }

  CafeTable? get currentTable => tableById(currentTableId);

  /// Label of [tableId] for messages ("5"), falling back to what the pending order remembers.
  String tableLabel(String? tableId) {
    final t = tableById(tableId);
    if (t != null) return t.label;
    if (pending != null && pending!.tableId == tableId) return pending!.tableLabel;
    return tableId ?? '';
  }

  // ------------------------------------------------------------ lifecycle

  /// Loads the persisted unconfirmed order (if any). Safe to call more than once.
  Future<void> load() async {
    try {
      _prefs ??= await SharedPreferences.getInstance();
    } on Object {
      return;
    }
    final raw = _prefs?.getString(_kWaiterPending);
    if (raw == null || raw.isEmpty) return;
    PendingWaiterOrder? p;
    try {
      p = PendingWaiterOrder.fromJson(jsonDecode(raw));
    } on Object {
      p = null;
    }
    final shop = _shopTag();
    if (p == null || (p.shop.isNotEmpty && shop.isNotEmpty && p.shop != shop)) {
      // Unreadable, or made for another shop: never send it here.
      await _prefs?.remove(_kWaiterPending);
      return;
    }
    pending = p;
    draftTableId = p.tableId;
    draft = List<DraftLine>.of(p.lines);
    final g = p.body['guests'];
    if (g is num && g > 0) guests = g.toInt();
    _notify();
  }

  @override
  void dispose() {
    _disposed = true;
    _timer?.cancel();
    _timer = null;
    super.dispose();
  }

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  Future<void> _persistPending() async {
    final p = pending;
    try {
      _prefs ??= await SharedPreferences.getInstance();
      if (p == null) {
        await _prefs?.remove(_kWaiterPending);
      } else {
        await _prefs?.setString(_kWaiterPending, jsonEncode(p.toJson()));
      }
    } on Object {
      // Storage trouble must not stop the waiter; the in-memory pending still protects this session.
    }
  }

  // ------------------------------------------------------------ polling

  Timer? _timer;
  bool _tablesVisible = false;
  bool _foreground = true;

  /// The tables grid (the tab) is on screen.
  void setTablesVisible(bool visible) {
    if (_tablesVisible == visible) return;
    _tablesVisible = visible;
    _updateTimer();
    if (visible) unawaited(refreshTables(silent: tables.isNotEmpty));
  }

  /// App resumed / paused.
  void setForeground(bool fg) {
    if (_foreground == fg) return;
    _foreground = fg;
    _updateTimer();
    if (fg && (_tablesVisible || currentTableId != null)) unawaited(_tick());
  }

  bool get isPolling => _timer != null;

  void _updateTimer() {
    final want = !_disposed && _foreground && (_tablesVisible || currentTableId != null);
    if (want && _timer == null) {
      _timer = Timer.periodic(pollInterval, (_) => unawaited(_tick()));
    } else if (!want && _timer != null) {
      _timer?.cancel();
      _timer = null;
    }
  }

  Future<void> _tick() async {
    if (_disposed) return;
    await refreshTables(silent: true);
    if (currentTableId != null) await refreshOrder(silent: true);
  }

  // ------------------------------------------------------------ loading

  bool _tablesInFlight = false;

  Future<void> refreshTables({bool silent = false}) async {
    if (_tablesInFlight) return;
    final api = _api();
    if (api == null) {
      tables = [];
      tablesErrorKind = WaiterError.notPaired;
      tablesError = waiterErrorMessage(WaiterError.notPaired);
      _notify();
      return;
    }
    _tablesInFlight = true;
    if (!silent) {
      tablesLoading = true;
      _notify();
    }
    final r = await api.fetchTables();
    _tablesInFlight = false;
    if (_disposed) return;
    tablesLoading = false;
    if (r.ok) {
      tables = r.value!;
      tablesError = null;
      tablesErrorKind = null;
      tablesUpdatedAt = DateTime.now();
      unawaited(refreshCalls());
    } else {
      // Keep the last list on screen; just say why it is not fresh.
      tablesError = r.message;
      tablesErrorKind = r.error;
    }
    _notify();
  }

  bool _callsInFlight = false;

  /// Guest calls; any failure (an older kassa = 404, Wi-Fi trouble) keeps the screen quiet: the last list stays,
  /// a 404 clears it.
  Future<void> refreshCalls() async {
    if (_callsInFlight) return;
    final api = _api();
    if (api == null) return;
    _callsInFlight = true;
    final r = await api.fetchCalls();
    _callsInFlight = false;
    if (_disposed) return;
    if (r.ok) {
      calls = r.value!.enabled ? r.value!.calls : [];
    } else if (r.error == WaiterError.notFound || r.error == WaiterError.notAvailable) {
      calls = [];
    } else {
      return;
    }
    _notify();
  }

  /// "OK" on a guest call: gone from the list at once; on failure the next refresh brings it back.
  Future<void> dismissCall(String id) async {
    calls = [for (final c in calls) if (c.id != id) c];
    _notify();
    final api = _api();
    if (api == null) return;
    final r = await api.dismissCall(id);
    if (_disposed) return;
    if (!r.ok && r.error != WaiterError.notFound) unawaited(refreshCalls());
  }

  Future<void> loadMenu({bool force = false}) async {
    if (menuLoading) return;
    if (!force && !menu.isEmpty) return;
    final api = _api();
    if (api == null) {
      menuError = waiterErrorMessage(WaiterError.notPaired);
      _notify();
      return;
    }
    menuLoading = true;
    menuError = null;
    _notify();
    final r = await api.fetchMenu();
    if (_disposed) return;
    menuLoading = false;
    if (r.ok) {
      menu = r.value!;
    } else {
      menuError = r.message;
    }
    _notify();
  }

  /// Opens [table]'s order screen: loads its open order and the menu, and moves the cart to it when the
  /// cart is empty. The caller asks before leaving a non-empty cart of another table ([canOpenTable]).
  Future<void> openTable(CafeTable table) async {
    currentTableId = table.id;
    order = null;
    orderError = null;
    orderLoading = false;
    if (draftTableId != table.id && draft.isEmpty && pending == null) {
      draftTableId = table.id;
      guests = 1;
    }
    _updateTimer();
    _notify();
    // Availability and prices change during the day: refresh (the old menu stays visible meanwhile).
    unawaited(loadMenu(force: true));
    await refreshOrder();
    final o = order;
    if (o != null && draftTableId == table.id && draft.isEmpty && o.guests > 0) {
      guests = o.guests;
      _notify();
    }
  }

  /// False when the cart (or an unconfirmed send) belongs to another table.
  bool canOpenTable(String tableId) =>
      pending == null ? (draft.isEmpty || draftTableId == tableId) : pending!.tableId == tableId;

  /// Leaves the order screen.
  void closeTable() {
    currentTableId = null;
    order = null;
    orderError = null;
    orderLoading = false;
    _updateTimer();
    _notify();
  }

  /// Table whose order request is on the way (a request for another table may run alongside).
  String? _orderInFlightFor;

  Future<void> refreshOrder({bool silent = false}) async {
    final tableId = currentTableId;
    if (tableId == null || _orderInFlightFor == tableId) return;
    final api = _api();
    if (api == null) {
      orderError = waiterErrorMessage(WaiterError.notPaired);
      _notify();
      return;
    }
    // The table list is the truth (a table paid at the kassa has no open order any more); the order
    // we already show is used only when the list does not know the table.
    final known = tableById(tableId);
    final orderId = known != null ? known.openOrderId : order?.id;
    if (orderId == null) {
      order = null;
      orderError = null;
      _notify();
      return;
    }
    _orderInFlightFor = tableId;
    if (!silent) {
      orderLoading = true;
      _notify();
    }
    final r = await api.fetchOrder(orderId);
    if (_orderInFlightFor == tableId) _orderInFlightFor = null;
    if (_disposed) return;
    if (currentTableId != tableId) return; // the waiter left meanwhile
    orderLoading = false;
    if (r.ok) {
      order = r.value;
      orderError = null;
    } else if (r.error == WaiterError.notFound) {
      // Paid / closed at the kassa.
      order = null;
      orderError = null;
    } else {
      orderError = r.message;
    }
    _notify();
  }

  // ------------------------------------------------------------ cart

  int _keySeq = 0;

  /// Adds a dish (merging with an identical line: same modifiers, combo picks and note). False when the cart is locked or [qty] < 1.
  bool addToDraft(
    CafeMenuItem item, {
    List<ModifierOption> modifiers = const [],
    List<ComboPick> comboPicks = const [],
    String note = '',
    int qty = 1,
    String? tableId,
  }) {
    if (draftLocked || qty < 1 || !item.available) return false;
    final target = tableId ?? currentTableId ?? draftTableId;
    if (target == null) return false;
    if (draftTableId != target) {
      if (draft.isNotEmpty) return false;
      draftTableId = target;
    }
    final line = DraftLine(
      key: 'd${DateTime.now().microsecondsSinceEpoch}-${_keySeq++}',
      productId: item.productId,
      name: item.name,
      basePrice: item.price,
      qty: qty,
      note: note.trim(),
      modifiers: modifiers,
      comboPicks: comboPicks,
    );
    final i = draft.indexWhere((l) => l.sameDishAs(line));
    if (i >= 0) {
      draft[i] = draft[i].copyWith(qty: draft[i].qty + qty);
    } else {
      draft.add(line);
    }
    sendError = null;
    _notify();
    return true;
  }

  /// Sets a cart line's quantity; 0 removes it.
  bool setLineQty(String key, int qty) {
    if (draftLocked) return false;
    final i = draft.indexWhere((l) => l.key == key);
    if (i < 0) return false;
    if (qty <= 0) {
      draft.removeAt(i);
    } else {
      draft[i] = draft[i].copyWith(qty: qty > 999 ? 999 : qty);
    }
    _notify();
    return true;
  }

  bool setLineNote(String key, String note) {
    if (draftLocked) return false;
    final i = draft.indexWhere((l) => l.key == key);
    if (i < 0) return false;
    draft[i] = draft[i].copyWith(note: note.trim());
    _notify();
    return true;
  }

  void setGuests(int value) {
    if (draftLocked) return;
    guests = value < 1 ? 1 : (value > 99 ? 99 : value);
    _notify();
  }

  void clearDraft() {
    if (draftLocked) return;
    draft = [];
    sendError = null;
    _notify();
  }

  // ------------------------------------------------------------ send

  /// "Oshxonaga yuborish" (also the retry of an unconfirmed send). Returns the kassa's answer.
  Future<WaiterResult<OpenOrder>> send() async {
    if (sending) {
      return const WaiterResult.fail(WaiterError.validation, detail: 'Yuborilmoqda...');
    }
    final api = _api();
    if (api == null) {
      sendError = waiterErrorMessage(WaiterError.notPaired);
      _notify();
      return const WaiterResult.fail(WaiterError.notPaired);
    }
    var p = pending;
    if (p == null) {
      final tableId = draftTableId;
      final waiter = _waiterName().trim();
      if (tableId == null || draft.isEmpty) {
        return const WaiterResult.fail(WaiterError.validation, detail: "Savat bo'sh");
      }
      if (waiter.isEmpty) {
        return const WaiterResult.fail(
          WaiterError.validation,
          detail: 'Avval ofitsiant ismini kiriting',
        );
      }
      final id = _newRequestId();
      p = PendingWaiterOrder(
        clientRequestId: id,
        tableId: tableId,
        tableLabel: tableLabel(tableId),
        body: buildOrderRequest(
          clientRequestId: id,
          tableId: tableId,
          waiter: waiter,
          guests: guests,
          lines: draft,
        ),
        lines: List<DraftLine>.of(draft),
        shop: _shopTag(),
      );
      pending = p;
      // Stored BEFORE the request leaves the phone: a crash mid-request still retries with this id.
      await _persistPending();
    }
    sending = true;
    sendError = null;
    _notify();
    final r = await api.sendOrder(p.body);
    sending = false;
    if (r.ok) {
      final o = r.value!;
      pending = null;
      await _persistPending();
      if (draftTableId == p.tableId) draft = [];
      if (currentTableId == p.tableId) order = o;
      tables = [
        for (final t in tables)
          if (t.id == p.tableId)
            CafeTable(
              id: t.id,
              label: t.label,
              zone: t.zone,
              seats: t.seats,
              openOrderId: o.id,
              total: o.total,
              openedAt: o.openedAt ?? t.openedAt,
              waiter: o.waiter.isNotEmpty ? o.waiter : t.waiter,
            )
          else
            t,
      ];
      sendError = null;
    } else if (r.definitelyRejected) {
      // The kassa refused it: nothing was added, so the cart is unlocked for fixing (a new id next time).
      pending = null;
      await _persistPending();
      sendError = r.message;
    } else {
      // Maybe applied, maybe not: keep the same id for the retry.
      sendError = r.message;
    }
    _notify();
    return r;
  }

  /// Drops an unconfirmed send and unlocks the cart (the dishes stay in it). The kassa may already have
  /// them — the UI warns before calling this.
  Future<void> discardPending() async {
    final p = pending;
    if (p == null) return;
    pending = null;
    draftTableId = p.tableId;
    draft = List<DraftLine>.of(p.lines);
    sendError = null;
    await _persistPending();
    _notify();
  }
}
