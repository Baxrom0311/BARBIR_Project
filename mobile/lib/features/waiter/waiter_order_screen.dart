import 'package:flutter/material.dart';

import '../../core/state/app_controller.dart';
import '../../core/state/waiter_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../models/cafe_waiter.dart';
import 'modifier_sheet.dart';
import 'waiter_screen.dart';

/// One table: menu (categories + dish cards) → cart → "Oshxonaga yuborish", and the table's existing
/// order lines (sent to the kitchen = ✓). Payment is never taken here — only at the kassa.
class WaiterOrderScreen extends StatefulWidget {
  const WaiterOrderScreen({
    super.key,
    required this.controller,
    required this.waiter,
    required this.tableId,
  });

  final AppController controller;
  final WaiterController waiter;
  final String tableId;

  @override
  State<WaiterOrderScreen> createState() => _WaiterOrderScreenState();
}

class _WaiterOrderScreenState extends State<WaiterOrderScreen>
    with SingleTickerProviderStateMixin {
  late final TabController _tabs = TabController(length: 3, vsync: this);
  int _category = 0;

  @override
  void dispose() {
    _tabs.dispose();
    super.dispose();
  }

  WaiterController get _w => widget.waiter;

  void _snack(String text, Color color, {SnackBarAction? action}) {
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          backgroundColor: color,
          content: Text(text),
          action: action,
          duration: const Duration(seconds: 3),
        ),
      );
  }

  Future<void> _onItemTap(CafeMenuItem item, {bool forceSheet = false}) async {
    if (!item.available) {
      _snack(
        item.stopped
            ? '${item.name}: ${item.stopLabel} (stop-list)'
            : '${item.name} hozir yo\'q',
        BariBizColors.omborOrange,
      );
      return;
    }
    if (_w.draftLocked) {
      _snack(
        'Oldingi yuborish tasdiqlanmagan — avval "Qayta yuborish"ni bosing',
        BariBizColors.omborOrange,
      );
      return;
    }
    final groups = _w.menu.groupsFor(item);
    // A combo with swappable parts always opens the sheet (default parts preselected); a plain combo adds directly.
    final slots = item.swappableSlots;
    if (groups.isEmpty && slots.isEmpty && !forceSheet) {
      if (_w.addToDraft(item, tableId: widget.tableId)) {
        _snack("+1 ${item.name}", BariBizColors.kassaEmerald);
      }
      return;
    }
    final choice = await showDishSheet(context, item: item, groups: groups, comboSlots: slots);
    if (choice == null || !mounted) return;
    if (_w.addToDraft(
      item,
      modifiers: choice.modifiers,
      comboPicks: choice.comboPicks,
      note: choice.note,
      qty: choice.qty,
      tableId: widget.tableId,
    )) {
      _snack('+${choice.qty} ${item.name}', BariBizColors.kassaEmerald);
    }
  }

  Future<void> _send() async {
    if (_w.pending == null && widget.controller.waiterName.trim().isEmpty) {
      final name = await askWaiterName(context, widget.controller);
      if (name == null || !mounted) return;
    }
    final r = await _w.send();
    if (!mounted) return;
    if (r.ok) {
      final o = r.value!;
      _snack(
        sentMessage(o),
        o.kitchenFailed ? BariBizColors.omborOrange : BariBizColors.kassaEmerald,
      );
      _tabs.animateTo(2);
    } else {
      _snack(
        r.message,
        BariBizColors.danger,
        action: _w.pending != null
            ? SnackBarAction(
                label: 'Qayta',
                textColor: Colors.white,
                onPressed: _send,
              )
            : null,
      );
    }
  }

  Future<void> _discardPending() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Yuborishni bekor qilish?'),
        content: const Text(
          "Buyurtma kassaga yetib borgan bo'lishi mumkin. Avval kassada yoki "
          '"Buyurtma" bo\'limida tekshiring — aks holda taomlar ikki marta tushishi mumkin. '
          'Taomlar savatda qoladi.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text("Yo'q"),
          ),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: BariBizColors.danger),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('Bekor qilish'),
          ),
        ],
      ),
    );
    if (ok == true) await _w.discardPending();
  }

  Future<void> _editNote(DraftLine line) async {
    final ctrl = TextEditingController(text: line.note);
    final v = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(line.name),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final chip in kWaiterNoteChips)
                  ActionChip(
                    label: Text(chip),
                    onPressed: () {
                      final t = ctrl.text.trim();
                      if (t.split(', ').contains(chip)) return;
                      ctrl.text = t.isEmpty ? chip : '$t, $chip';
                    },
                  ),
              ],
            ),
            const SizedBox(height: 8),
            TextField(
              controller: ctrl,
              maxLength: 120,
              decoration: const InputDecoration(hintText: 'Izoh', counterText: ''),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Bekor'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(ctrl.text),
            child: const Text('Saqlash'),
          ),
        ],
      ),
    );
    if (v != null) _w.setLineNote(line.key, v);
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: _w,
      builder: (context, _) {
        final w = _w;
        final table = w.tableById(widget.tableId);
        final label = w.tableLabel(widget.tableId);
        final isMyDraft = w.draftTableId == widget.tableId;
        final draftCount = isMyDraft ? w.draftCount : 0;
        final orderCount = w.order?.lines.where((l) => !l.isModifier).length ?? 0;
        return Scaffold(
          appBar: AppBar(
            title: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '$label-stol',
                  style: const TextStyle(fontWeight: FontWeight.w900),
                ),
                if (table != null && (table.zone.isNotEmpty || table.isBusy))
                  Text(
                    [
                      if (table.zone.isNotEmpty) table.zone,
                      if (table.isBusy && table.openedAt != null)
                        '${waiterClock(table.openedAt)} dan',
                      if (table.isBusy) "${formatUzs(table.total)} so'm",
                    ].join(' · '),
                    style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600),
                  ),
              ],
            ),
            actions: [
              IconButton(
                tooltip: 'Yangilash',
                onPressed: () {
                  w.refreshOrder();
                  w.loadMenu(force: true);
                },
                icon: const Icon(Icons.refresh_rounded),
              ),
            ],
            bottom: TabBar(
              controller: _tabs,
              labelStyle: const TextStyle(fontWeight: FontWeight.w800, fontSize: 13.5),
              indicatorColor: BariBizColors.omborOrange,
              labelColor: BariBizColors.omborOrange,
              tabs: [
                const Tab(text: 'Menyu'),
                Tab(text: draftCount > 0 ? 'Savat ($draftCount)' : 'Savat'),
                Tab(text: orderCount > 0 ? 'Buyurtma ($orderCount)' : 'Buyurtma'),
              ],
            ),
          ),
          body: TabBarView(
            controller: _tabs,
            children: [
              _menuTab(w),
              _cartTab(w, isMyDraft),
              _orderTab(w),
            ],
          ),
          bottomNavigationBar: (isMyDraft && (w.draft.isNotEmpty || w.pending != null))
              ? _sendBar(w)
              : null,
        );
      },
    );
  }

  // ------------------------------------------------------------ menu

  Widget _menuTab(WaiterController w) {
    final menu = w.menu;
    if (menu.isEmpty) {
      if (w.menuLoading) return const Center(child: CircularProgressIndicator());
      return _Centered(
        icon: w.menuError != null ? Icons.error_outline_rounded : Icons.restaurant_menu_rounded,
        text: w.menuError ?? "Menyu bo'sh. Kassada taomlarni qo'shing",
        actionLabel: 'Qayta urinish',
        onAction: () => w.loadMenu(force: true),
      );
    }
    final cats = menu.categories;
    final idx = _category < cats.length ? _category : 0;
    final items = cats[idx].items;
    return Column(
      children: [
        SizedBox(
          height: 56,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            itemCount: cats.length,
            separatorBuilder: (_, _) => const SizedBox(width: 8),
            itemBuilder: (context, i) {
              final sel = i == idx;
              return ChoiceChip(
                key: Key('waiter-cat-$i'),
                label: Text(cats[i].name),
                selected: sel,
                showCheckmark: false,
                selectedColor: BariBizColors.omborOrange,
                labelStyle: TextStyle(
                  fontWeight: FontWeight.w800,
                  color: sel ? Colors.white : null,
                ),
                onSelected: (_) => setState(() => _category = i),
              );
            },
          ),
        ),
        Expanded(
          child: GridView.builder(
            padding: const EdgeInsets.fromLTRB(12, 4, 12, 16),
            gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
              maxCrossAxisExtent: 180,
              mainAxisSpacing: 10,
              crossAxisSpacing: 10,
              childAspectRatio: 1.25,
            ),
            itemCount: items.length,
            itemBuilder: (context, i) {
              final item = items[i];
              final inCart = w.draftTableId == widget.tableId
                  ? w.draft
                        .where((l) => l.productId == item.productId)
                        .fold<int>(0, (s, l) => s + l.qty)
                  : 0;
              return _DishCard(
                item: item,
                hasModifiers: w.menu.groupsFor(item).isNotEmpty || item.hasComboChoices,
                inCart: inCart,
                onTap: () => _onItemTap(item),
                onLongPress: () => _onItemTap(item, forceSheet: true),
              );
            },
          ),
        ),
      ],
    );
  }

  // ------------------------------------------------------------ cart

  Widget _cartTab(WaiterController w, bool isMyDraft) {
    final locked = w.draftLocked;
    final lines = isMyDraft ? w.draft : const <DraftLine>[];
    if (lines.isEmpty) {
      return _Centered(
        icon: Icons.shopping_basket_outlined,
        text: "Savat bo'sh. Menyudan taom tanlang",
        actionLabel: 'Menyuga',
        onAction: () => _tabs.animateTo(0),
      );
    }
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return ListView(
      padding: const EdgeInsets.fromLTRB(12, 12, 12, 24),
      children: [
        if (locked)
          Container(
            margin: const EdgeInsets.only(bottom: 10),
            padding: const EdgeInsets.all(12),
            decoration: BoxDecoration(
              color: BariBizColors.omborOrange.withValues(alpha: 0.12),
              borderRadius: BorderRadius.circular(14),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  w.sendError ??
                      'Yuborish tasdiqlanmadi. "Qayta yuborish" — taomlar ikki marta tushmaydi.',
                  style: const TextStyle(fontWeight: FontWeight.w700),
                ),
                Align(
                  alignment: Alignment.centerRight,
                  child: TextButton(
                    key: const Key('waiter-discard-pending'),
                    onPressed: w.sending ? null : _discardPending,
                    child: const Text('Bekor qilish'),
                  ),
                ),
              ],
            ),
          )
        else if (w.sendError != null)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: Text(
              w.sendError!,
              style: const TextStyle(color: BariBizColors.danger, fontWeight: FontWeight.w700),
            ),
          ),
        Row(
          children: [
            const Icon(Icons.people_alt_outlined, size: 20),
            const SizedBox(width: 8),
            const Expanded(
              child: Text('Mehmonlar', style: TextStyle(fontWeight: FontWeight.w800)),
            ),
            WaiterQtyButtons(
              keyPrefix: 'waiter-guests',
              value: w.guests,
              onChanged: locked ? (_) {} : w.setGuests,
            ),
          ],
        ),
        const Divider(height: 20),
        for (final l in lines)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 6),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        l.name,
                        style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w800),
                      ),
                      if (l.comboPicks.isNotEmpty)
                        Text(
                          comboPicksLabel(l.comboPicks),
                          style: TextStyle(fontSize: 12.5, color: muted),
                        ),
                      if (l.modifiers.isNotEmpty)
                        Text(
                          '+ ${l.modifiers.map((m) => m.name).join(', ')}',
                          style: TextStyle(fontSize: 12.5, color: muted),
                        ),
                      if (l.note.isNotEmpty)
                        Text(
                          l.note,
                          style: const TextStyle(
                            fontSize: 12.5,
                            fontStyle: FontStyle.italic,
                            color: BariBizColors.omborOrange,
                          ),
                        ),
                      Text(
                        "${formatUzs(l.lineTotal)} so'm",
                        style: const TextStyle(
                          fontSize: 13,
                          fontWeight: FontWeight.w700,
                          fontFeatures: [FontFeature.tabularFigures()],
                        ),
                      ),
                      if (!locked)
                        TextButton.icon(
                          style: TextButton.styleFrom(
                            padding: EdgeInsets.zero,
                            minimumSize: const Size(0, 40),
                          ),
                          onPressed: () => _editNote(l),
                          icon: const Icon(Icons.edit_note_rounded, size: 18),
                          label: const Text('Izoh'),
                        ),
                    ],
                  ),
                ),
                if (locked)
                  Text(
                    '× ${l.qty}',
                    style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w900),
                  )
                else
                  WaiterQtyButtons(
                    keyPrefix: 'cart-${l.key}',
                    value: l.qty,
                    min: 0,
                    max: 999,
                    onChanged: (v) => w.setLineQty(l.key, v),
                  ),
              ],
            ),
          ),
      ],
    );
  }

  Widget _sendBar(WaiterController w) {
    final locked = w.draftLocked;
    final total = locked ? w.pending!.total : w.draftTotal;
    return SafeArea(
      top: false,
      child: Container(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 10),
        decoration: BoxDecoration(
          color: Theme.of(context).colorScheme.surface,
          border: Border(top: BorderSide(color: Theme.of(context).dividerColor)),
        ),
        child: Row(
          children: [
            Expanded(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    "${w.draftCount} ta taom",
                    style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600),
                  ),
                  FittedBox(
                    fit: BoxFit.scaleDown,
                    alignment: Alignment.centerLeft,
                    child: Text(
                      "${formatUzs(total)} so'm",
                      style: const TextStyle(
                        fontSize: 18,
                        fontWeight: FontWeight.w900,
                        fontFeatures: [FontFeature.tabularFigures()],
                      ),
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(width: 10),
            FilledButton.icon(
              key: const Key('waiter-send'),
              style: FilledButton.styleFrom(
                backgroundColor: locked ? BariBizColors.omborOrange : BariBizColors.kassaEmerald,
                foregroundColor: Colors.white,
                minimumSize: const Size(150, 52),
                shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              ),
              onPressed: w.sending ? null : _send,
              icon: w.sending
                  ? const SizedBox(
                      width: 18,
                      height: 18,
                      child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                    )
                  : Icon(locked ? Icons.refresh_rounded : Icons.send_rounded),
              label: Text(
                locked ? 'Qayta yuborish' : 'Oshxonaga yuborish',
                style: const TextStyle(fontWeight: FontWeight.w900),
              ),
            ),
          ],
        ),
      ),
    );
  }

  // ------------------------------------------------------------ existing order

  Widget _orderTab(WaiterController w) {
    final o = w.order;
    if (o == null) {
      if (w.orderLoading) return const Center(child: CircularProgressIndicator());
      return _Centered(
        icon: w.orderError != null ? Icons.error_outline_rounded : Icons.receipt_long_outlined,
        text: w.orderError ?? "Bu stolda hali buyurtma yo'q",
        actionLabel: 'Yangilash',
        onAction: () => w.refreshOrder(),
      );
    }
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return RefreshIndicator(
      onRefresh: () => w.refreshOrder(),
      child: ListView(
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(12, 12, 12, 24),
        children: [
          if (w.orderError != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Text(
                w.orderError!,
                style: const TextStyle(color: BariBizColors.danger, fontWeight: FontWeight.w600),
              ),
            ),
          Text(
            [
              if (o.waiter.isNotEmpty) o.waiter,
              if (o.guests > 0) '${o.guests} mehmon',
              if (o.openedAt != null) '${waiterClock(o.openedAt)} dan',
            ].join(' · '),
            style: TextStyle(fontSize: 12.5, color: muted, fontWeight: FontWeight.w600),
          ),
          if (o.note.isNotEmpty)
            Text(o.note, style: const TextStyle(fontStyle: FontStyle.italic)),
          const Divider(height: 18),
          for (final l in o.lines)
            Padding(
              padding: EdgeInsets.only(left: l.isModifier ? 22 : 0, top: 5, bottom: 5),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Icon(
                    l.sentToKitchen ? Icons.check_circle_rounded : Icons.schedule_rounded,
                    size: l.isModifier ? 16 : 20,
                    color: l.sentToKitchen ? BariBizColors.kassaEmerald : BariBizColors.warning,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          l.isModifier ? '+ ${l.name}' : l.name,
                          style: TextStyle(
                            fontSize: l.isModifier ? 13 : 15,
                            fontWeight: l.isModifier ? FontWeight.w600 : FontWeight.w800,
                          ),
                        ),
                        // Combo parts chosen by the waiter, as the kassa stored them.
                        for (final part in l.comboItems)
                          Text(
                            '– $part',
                            style: TextStyle(fontSize: 12.5, color: muted),
                          ),
                        if (l.note.isNotEmpty)
                          Text(
                            l.note,
                            style: const TextStyle(
                              fontSize: 12.5,
                              fontStyle: FontStyle.italic,
                              color: BariBizColors.omborOrange,
                            ),
                          ),
                        if (!l.sentToKitchen && !l.isModifier)
                          Text(
                            'Oshxonaga yuborilmagan',
                            style: TextStyle(fontSize: 11.5, color: muted),
                          ),
                      ],
                    ),
                  ),
                  Text(
                    "${l.qty} × ${formatUzs(l.price)}",
                    style: const TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w700,
                      fontFeatures: [FontFeature.tabularFigures()],
                    ),
                  ),
                ],
              ),
            ),
          const Divider(height: 18),
          Row(
            children: [
              const Expanded(
                child: Text('Jami', style: TextStyle(fontSize: 16, fontWeight: FontWeight.w900)),
              ),
              Text(
                "${formatUzs(o.total)} so'm",
                style: const TextStyle(
                  fontSize: 18,
                  fontWeight: FontWeight.w900,
                  fontFeatures: [FontFeature.tabularFigures()],
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Text(
            "To'lov kassada qabul qilinadi",
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 12, color: muted),
          ),
        ],
      ),
    );
  }
}

class _DishCard extends StatelessWidget {
  const _DishCard({
    required this.item,
    required this.hasModifiers,
    required this.inCart,
    required this.onTap,
    required this.onLongPress,
  });

  final CafeMenuItem item;
  final bool hasModifiers;
  final int inCart;
  final VoidCallback onTap;
  final VoidCallback onLongPress;

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final card = isDark ? BariBizColors.darkCard : BariBizColors.lightCard;
    final border = isDark ? BariBizColors.darkBorder : BariBizColors.lightBorder;
    return Opacity(
      opacity: item.available ? 1 : 0.45,
      child: Material(
        color: card,
        borderRadius: BorderRadius.circular(16),
        child: InkWell(
          key: Key('waiter-dish-${item.productId}'),
          borderRadius: BorderRadius.circular(16),
          onTap: onTap,
          onLongPress: item.available ? onLongPress : null,
          child: Container(
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(16),
              border: Border.all(
                color: inCart > 0 ? BariBizColors.omborOrange : border,
                width: inCart > 0 ? 2 : 1,
              ),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  child: Text(
                    item.name,
                    maxLines: 3,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 14.5, fontWeight: FontWeight.w800),
                  ),
                ),
                Row(
                  children: [
                    Expanded(
                      child: FittedBox(
                        fit: BoxFit.scaleDown,
                        alignment: Alignment.centerLeft,
                        child: Text(
                          item.available ? "${formatUzs(item.price)} so'm" : item.unavailableLabel,
                          style: TextStyle(
                            fontSize: 13.5,
                            fontWeight: FontWeight.w900,
                            color: item.available ? null : BariBizColors.danger,
                            fontFeatures: const [FontFeature.tabularFigures()],
                          ),
                        ),
                      ),
                    ),
                    if (hasModifiers)
                      Icon(Icons.tune_rounded, size: 16, color: muted),
                    if (inCart > 0) ...[
                      const SizedBox(width: 4),
                      Container(
                        padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
                        decoration: BoxDecoration(
                          color: BariBizColors.omborOrange,
                          borderRadius: BorderRadius.circular(10),
                        ),
                        child: Text(
                          '$inCart',
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 12,
                            fontWeight: FontWeight.w900,
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _Centered extends StatelessWidget {
  const _Centered({
    required this.icon,
    required this.text,
    required this.actionLabel,
    required this.onAction,
  });

  final IconData icon;
  final String text;
  final String actionLabel;
  final VoidCallback onAction;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 52, color: BariBizColors.lightTextMuted),
            const SizedBox(height: 10),
            Text(
              text,
              textAlign: TextAlign.center,
              style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: 14),
            OutlinedButton(
              style: OutlinedButton.styleFrom(minimumSize: const Size(150, 48)),
              onPressed: onAction,
              child: Text(actionLabel),
            ),
          ],
        ),
      ),
    );
  }
}
