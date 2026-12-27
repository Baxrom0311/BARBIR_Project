import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/services/waiter_api.dart';
import '../../core/state/app_controller.dart';
import '../../core/state/waiter_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../models/cafe_waiter.dart';
import '../../models/guest_call.dart';
import 'waiter_order_screen.dart';

/// "HH:MM" of [t] in the phone's local time.
String waiterClock(DateTime? t) {
  if (t == null) return '';
  final l = t.toLocal();
  String two(int v) => v.toString().padLeft(2, '0');
  return '${two(l.hour)}:${two(l.minute)}';
}

/// How long a table has been open: "5 daq", "1 soat 20 daq".
String waiterElapsed(DateTime? t, {DateTime? now}) {
  if (t == null) return '';
  final m = (now ?? DateTime.now()).difference(t).inMinutes;
  if (m < 1) return 'hozir';
  if (m < 60) return '$m daq';
  final h = m ~/ 60;
  final r = m % 60;
  return r == 0 ? '$h soat' : '$h soat $r daq';
}

/// Asks for the waiter's name; saves it and returns it (null when cancelled).
Future<String?> askWaiterName(BuildContext context, AppController c) async {
  final ctrl = TextEditingController(text: c.waiterName);
  final name = await showDialog<String>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: const Text('Ofitsiant ismi'),
      content: TextField(
        key: const Key('waiter-name-input'),
        controller: ctrl,
        autofocus: true,
        textCapitalization: TextCapitalization.words,
        decoration: const InputDecoration(hintText: 'Masalan: Ali'),
        onSubmitted: (v) => Navigator.of(ctx).pop(v),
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
  // Not disposed here: the dialog's closing animation may still read it (it is garbage collected).
  final v = name?.trim() ?? '';
  if (v.isEmpty) return null;
  await c.setWaiterName(v);
  return v;
}

/// The "Ofitsiant" tab: tables grid (free / busy, total, time), polled every few seconds while visible.
class WaiterScreen extends StatefulWidget {
  const WaiterScreen({
    super.key,
    required this.controller,
    required this.waiter,
    required this.active,
    this.onOpenSettings,
  });

  final AppController controller;
  final WaiterController waiter;

  /// The tab is selected (polling runs only then).
  final bool active;
  final VoidCallback? onOpenSettings;

  @override
  State<WaiterScreen> createState() => _WaiterScreenState();
}

class _WaiterScreenState extends State<WaiterScreen> with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    widget.waiter.setTablesVisible(widget.active);
  }

  @override
  void didUpdateWidget(covariant WaiterScreen old) {
    super.didUpdateWidget(old);
    if (old.waiter != widget.waiter) old.waiter.setTablesVisible(false);
    widget.waiter.setTablesVisible(widget.active);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    widget.waiter.setTablesVisible(false);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    widget.waiter.setForeground(state == AppLifecycleState.resumed);
  }

  Future<void> _openTable(CafeTable t) async {
    final w = widget.waiter;
    if (!w.canOpenTable(t.id)) {
      final p = w.pending;
      if (p != null) {
        _snack(
          'Avval ${w.tableLabel(p.tableId)}-stol buyurtmasini kassaga yuboring yoki bekor qiling',
          BariBizColors.omborOrange,
        );
        return;
      }
      final ok = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Savatni tozalash?'),
          content: Text(
            'Savatda ${w.tableLabel(w.draftTableId)}-stol uchun ${w.draftCount} ta taom bor. '
            'Ular yuborilmagan. Tozalab, ${t.label}-stolni ochamizmi?',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(false),
              child: const Text("Yo'q"),
            ),
            FilledButton(
              style: FilledButton.styleFrom(backgroundColor: BariBizColors.danger),
              onPressed: () => Navigator.of(ctx).pop(true),
              child: const Text('Tozalash'),
            ),
          ],
        ),
      );
      if (ok != true || !mounted) return;
      w.clearDraft();
    }
    unawaited(w.openTable(t));
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => WaiterOrderScreen(
          controller: widget.controller,
          waiter: w,
          tableId: t.id,
        ),
      ),
    );
    w.closeTable();
  }

  Future<void> _retryPending() async {
    // The pending body already carries the waiter's name: it is re-sent exactly as stored.
    final r = await widget.waiter.send();
    if (!mounted) return;
    if (r.ok) {
      _snack(sentMessage(r.value!), BariBizColors.kassaEmerald);
    } else {
      _snack(r.message, BariBizColors.danger);
    }
  }

  void _snack(String text, Color color) {
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(backgroundColor: color, content: Text(text)));
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final w = widget.waiter;
    return AnimatedBuilder(
      animation: Listenable.merge([c, w]),
      builder: (context, _) {
        return Scaffold(
          appBar: AppBar(
            title: const Text(
              'Ofitsiant',
              style: TextStyle(fontWeight: FontWeight.w900),
            ),
            actions: [
              TextButton.icon(
                key: const Key('waiter-name-chip'),
                onPressed: () => askWaiterName(context, c),
                icon: const Icon(Icons.badge_outlined, size: 20),
                label: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 120),
                  child: Text(
                    c.waiterName.isEmpty ? 'Ism kiriting' : c.waiterName,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
              IconButton(
                tooltip: 'Yangilash',
                onPressed: () => w.refreshTables(),
                icon: const Icon(Icons.refresh_rounded),
              ),
            ],
          ),
          body: _body(context, w),
        );
      },
    );
  }

  Widget _body(BuildContext context, WaiterController w) {
    if (w.notPaired) {
      return _NotPairedCard(onOpenSettings: widget.onOpenSettings);
    }
    final banners = <Widget>[
      for (final call in w.calls)
        GuestCallBanner(call: call, onDismiss: () => w.dismissCall(call.id)),
      if (w.pending != null) _pendingBanner(w),
      if (w.tablesError != null && w.tables.isNotEmpty)
        _ErrorStrip(text: w.tablesError!),
    ];
    if (w.tables.isEmpty) {
      return ListView(
        padding: const EdgeInsets.all(16),
        children: [
          ...banners,
          const SizedBox(height: 40),
          if (w.tablesLoading)
            const Center(child: CircularProgressIndicator())
          else
            _EmptyOrError(
              text: w.tablesError ??
                  "Stollar yo'q. Kassada Ombor → Sozlamalar → Stollar bo'limida qo'shing",
              isError: w.tablesError != null,
              onRetry: () => w.refreshTables(),
              onOpenSettings: w.tablesErrorKind == WaiterError.unauthorized
                  ? widget.onOpenSettings
                  : null,
            ),
        ],
      );
    }
    // Group by zone, keeping the kassa's order.
    final zones = <String, List<CafeTable>>{};
    for (final t in w.tables) {
      zones.putIfAbsent(t.zone, () => []).add(t);
    }
    final now = DateTime.now();
    return RefreshIndicator(
      onRefresh: () => w.refreshTables(),
      child: CustomScrollView(
        physics: const AlwaysScrollableScrollPhysics(),
        slivers: [
          if (banners.isNotEmpty)
            SliverPadding(
              padding: const EdgeInsets.fromLTRB(12, 12, 12, 0),
              sliver: SliverList(delegate: SliverChildListDelegate(banners)),
            ),
          for (final entry in zones.entries) ...[
            if (zones.length > 1 || entry.key.isNotEmpty)
              SliverPadding(
                padding: const EdgeInsets.fromLTRB(16, 14, 16, 4),
                sliver: SliverToBoxAdapter(
                  child: Text(
                    entry.key.isEmpty ? 'Boshqa' : entry.key,
                    style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w800),
                  ),
                ),
              ),
            SliverPadding(
              padding: const EdgeInsets.fromLTRB(12, 6, 12, 6),
              sliver: SliverGrid(
                gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
                  maxCrossAxisExtent: 130,
                  mainAxisSpacing: 10,
                  crossAxisSpacing: 10,
                  childAspectRatio: 0.95,
                ),
                delegate: SliverChildBuilderDelegate(
                  (context, i) {
                    final t = entry.value[i];
                    return _TableCard(
                      table: t,
                      now: now,
                      hasDraft: w.draftTableId == t.id &&
                          (w.draft.isNotEmpty || w.pending != null),
                      onTap: () => _openTable(t),
                    );
                  },
                  childCount: entry.value.length,
                ),
              ),
            ),
          ],
          const SliverToBoxAdapter(child: SizedBox(height: 24)),
        ],
      ),
    );
  }

  Widget _pendingBanner(WaiterController w) {
    final p = w.pending!;
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: BariBizColors.omborOrange.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: BariBizColors.omborOrange.withValues(alpha: 0.5)),
      ),
      child: Row(
        children: [
          const Icon(Icons.cloud_off_rounded, color: BariBizColors.omborOrange),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              '${w.tableLabel(p.tableId)}-stol buyurtmasi kassaga yetib bormadi '
              "(${formatUzs(p.total)} so'm)",
              style: const TextStyle(fontWeight: FontWeight.w700),
            ),
          ),
          const SizedBox(width: 8),
          FilledButton(
            key: const Key('waiter-retry-pending'),
            style: FilledButton.styleFrom(
              backgroundColor: BariBizColors.omborOrange,
              minimumSize: const Size(48, 44),
            ),
            onPressed: w.sending ? null : _retryPending,
            child: w.sending
                ? const SizedBox(
                    width: 18,
                    height: 18,
                    child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                  )
                : const Text('Qayta'),
          ),
        ],
      ),
    );
  }
}

/// Snack text after a successful send.
String sentMessage(OpenOrder o) {
  switch (o.kitchen) {
    case 'failed':
      return "Buyurtma qo'shildi, lekin oshxona printeri chiqarmadi — kassaga ayting";
    case 'skipped':
      return "Buyurtma stolga qo'shildi";
    default:
      return 'Oshxonaga yuborildi ✓';
  }
}

class _TableCard extends StatelessWidget {
  const _TableCard({
    required this.table,
    required this.now,
    required this.hasDraft,
    required this.onTap,
  });

  final CafeTable table;
  final DateTime now;
  final bool hasDraft;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final busy = table.isBusy;
    final accent = busy ? BariBizColors.omborOrange : BariBizColors.kassaEmerald;
    final card = isDark ? BariBizColors.darkCard : BariBizColors.lightCard;
    return Material(
      color: busy ? accent.withValues(alpha: isDark ? 0.18 : 0.10) : card,
      borderRadius: BorderRadius.circular(16),
      child: InkWell(
        key: Key('waiter-table-${table.id}'),
        borderRadius: BorderRadius.circular(16),
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.all(10),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(16),
            border: Border.all(
              color: hasDraft ? BariBizColors.info : accent.withValues(alpha: 0.45),
              width: hasDraft ? 2 : 1,
            ),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      table.label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontSize: 22, fontWeight: FontWeight.w900),
                    ),
                  ),
                  if (hasDraft)
                    const Icon(Icons.shopping_basket_rounded, size: 18, color: BariBizColors.info),
                ],
              ),
              Text(
                busy ? 'Band' : "Bo'sh",
                style: TextStyle(fontSize: 12, fontWeight: FontWeight.w800, color: accent),
              ),
              const Spacer(),
              if (busy) ...[
                FittedBox(
                  fit: BoxFit.scaleDown,
                  alignment: Alignment.centerLeft,
                  child: Text(
                    "${formatUzs(table.total)} so'm",
                    style: const TextStyle(
                      fontSize: 14,
                      fontWeight: FontWeight.w900,
                      fontFeatures: [FontFeature.tabularFigures()],
                    ),
                  ),
                ),
                Text(
                  [
                    if (table.openedAt != null) waiterElapsed(table.openedAt, now: now),
                    if (table.waiter.isNotEmpty) table.waiter,
                  ].join(' · '),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(fontSize: 11, color: muted, fontWeight: FontWeight.w600),
                ),
              ] else if (table.seats > 0)
                Text(
                  '${table.seats} kishilik',
                  style: TextStyle(fontSize: 11, color: muted, fontWeight: FontWeight.w600),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _NotPairedCard extends StatelessWidget {
  const _NotPairedCard({this.onOpenSettings});

  final VoidCallback? onOpenSettings;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(Icons.wifi_off_rounded, size: 56, color: BariBizColors.omborOrange),
            const SizedBox(height: 12),
            Text(
              waiterErrorMessage(WaiterError.notPaired),
              key: const Key('waiter-not-paired'),
              textAlign: TextAlign.center,
              style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
            ),
            if (onOpenSettings != null) ...[
              const SizedBox(height: 16),
              FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: BariBizColors.kassaEmerald,
                  minimumSize: const Size(200, 48),
                ),
                onPressed: onOpenSettings,
                icon: const Icon(Icons.wifi_tethering_rounded),
                label: const Text('POS Ulash'),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _EmptyOrError extends StatelessWidget {
  const _EmptyOrError({
    required this.text,
    required this.isError,
    required this.onRetry,
    this.onOpenSettings,
  });

  final String text;
  final bool isError;
  final VoidCallback onRetry;
  final VoidCallback? onOpenSettings;

  @override
  Widget build(BuildContext context) {
    return Column(
      children: [
        Icon(
          isError ? Icons.error_outline_rounded : Icons.table_restaurant_outlined,
          size: 52,
          color: isError ? BariBizColors.danger : BariBizColors.lightTextMuted,
        ),
        const SizedBox(height: 10),
        Text(
          text,
          textAlign: TextAlign.center,
          style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600),
        ),
        const SizedBox(height: 14),
        Wrap(
          spacing: 10,
          runSpacing: 10,
          alignment: WrapAlignment.center,
          children: [
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(minimumSize: const Size(140, 48)),
              onPressed: onRetry,
              icon: const Icon(Icons.refresh_rounded),
              label: const Text('Qayta urinish'),
            ),
            if (onOpenSettings != null)
              FilledButton(
                style: FilledButton.styleFrom(minimumSize: const Size(140, 48)),
                onPressed: onOpenSettings,
                child: const Text('POS Ulash'),
              ),
          ],
        ),
      ],
    );
  }
}

/// A guest call from a table QR card: "Stol 5: hisob so'ralmoqda" + "OK" (dismissed on the kassa and every phone).
class GuestCallBanner extends StatelessWidget {
  const GuestCallBanner({super.key, required this.call, required this.onDismiss});

  final GuestCall call;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final color = call.isBill ? BariBizColors.warning : BariBizColors.kassaEmerald;
    final age = call.ageText(DateTime.now());
    return Container(
      key: Key('guest-call-${call.id}'),
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.fromLTRB(12, 6, 6, 6),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.12),
        border: Border.all(color: color, width: 1.5),
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          Icon(call.isBill ? Icons.receipt_long_rounded : Icons.notifications_active_rounded, color: color),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(call.title, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w800)),
                if (age.isNotEmpty) Text(age, style: const TextStyle(fontSize: 12)),
              ],
            ),
          ),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: color, minimumSize: const Size(64, 44)),
            onPressed: onDismiss,
            child: const Text('OK', style: TextStyle(fontWeight: FontWeight.w800)),
          ),
        ],
      ),
    );
  }
}

class _ErrorStrip extends StatelessWidget {
  const _ErrorStrip({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      decoration: BoxDecoration(
        color: BariBizColors.danger.withValues(alpha: 0.10),
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          const Icon(Icons.sync_problem_rounded, size: 18, color: BariBizColors.danger),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              text,
              style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w600),
            ),
          ),
        ],
      ),
    );
  }
}
