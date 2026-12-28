import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/services/shifts_api.dart';
import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../core/utils/today_summary.dart';
import '../../core/widgets/failed_events_banner.dart';

const _tabular = TextStyle(fontFeatures: [FontFeature.tabularFigures()]);

/// "Bugun": the owner's 5-second answer. Today's sales, profit, open shifts and cash, and one chip per
/// thing that needs attention; every chip jumps to the list that fixes it.
///
/// Data: the shifts the server already returns (`GET /api/v1/shifts` + `/shifts/summary`) and what the
/// phone already holds (catalog, rejected sync events). No new endpoint is needed.
class TodayScreen extends StatefulWidget {
  const TodayScreen({
    super.key,
    required this.controller,
    required this.onJump,
    this.source,
    this.clock,
    this.reportFetcher,
  });

  final AppController controller;

  /// A chip was tapped: the shell switches to the right tab / filter.
  final void Function(TodayAlertKind kind) onJump;

  /// Shifts data source; defaults to the controller (tests pass a fake).
  final ShiftsSource? source;

  /// Fetches `/reports/today`; defaults to the controller when no custom [source] is given. A failure (or
  /// no fetcher) means the shifts-based approximation is shown with a "taxminiy" marker.
  final Future<ShiftsResult<TodayReport>> Function()? reportFetcher;

  /// Injected "now" for tests.
  final DateTime Function()? clock;

  @override
  State<TodayScreen> createState() => TodayScreenState();
}

class TodayScreenState extends State<TodayScreen> {
  bool _loading = false;
  bool _loadedOnce = false;
  String? _error;
  TodaySummary _today = TodaySummary.empty;
  ShiftsSummary? _shiftsSummary;
  TodayReport? _report;

  ShiftsSource get _source => widget.source ?? widget.controller.shiftsSource;
  DateTime _now() => (widget.clock ?? DateTime.now)();

  Future<ShiftsResult<TodayReport>> Function()? get _reportFetch =>
      widget.reportFetcher ??
      (widget.source == null ? widget.controller.fetchTodayReport : null);

  Future<ShiftsResult<TodayReport>> _loadReport() async {
    final f = _reportFetch;
    if (f == null) return const ShiftsResult.fail(ShiftsError.notAvailable);
    try {
      return await f();
    } on Object {
      return const ShiftsResult.fail(ShiftsError.network);
    }
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) unawaited(refresh());
    });
  }

  Future<void> refresh() async {
    if (_loading) return;
    setState(() {
      _loading = true;
      _error = null;
    });
    final results = await Future.wait<Object>([
      _source.fetchShifts(),
      _source.fetchShiftsSummary(),
      _loadReport(),
    ]);
    if (!mounted) return;
    final list = results[0] as ShiftsResult<ShiftsPage>;
    final sum = results[1] as ShiftsResult<ShiftsSummary>;
    final rep = results[2] as ShiftsResult<TodayReport>;
    setState(() {
      _loading = false;
      _loadedOnce = true;
      final shiftsBased = list.ok
          ? computeToday(list.value!.shifts, _now())
          : TodaySummary.empty;
      if (rep.ok) {
        _report = rep.value;
        _today = summaryFromReport(rep.value!, shiftsBased);
      } else {
        _report = null;
        if (list.ok) {
          _today = shiftsBased;
        } else {
          _error = list.message;
        }
      }
      if (sum.ok) _shiftsSummary = sum.value;
    });
  }

  List<TodayAlert> _alerts() {
    final ps = widget.controller.products;
    return buildTodayAlerts(
      low: ps.where((p) => p.isLowStock).length,
      out: ps.where((p) => p.isOutOfStock).length,
      expiring: ps.where((p) => p.isExpiringSoon()).length,
      pendingHandover: _shiftsSummary?.pendingHandover ?? 0,
      forgottenShifts: _shiftsSummary?.forgottenOpen ?? 0,
      rejectedSync: widget.controller.failedEvents.length,
    );
  }

  Color _alertColor(TodayAlertKind k) => switch (k) {
    TodayAlertKind.rejectedSync => BariBizColors.danger,
    TodayAlertKind.out => BariBizColors.danger,
    TodayAlertKind.forgottenShift => BariBizColors.danger,
    TodayAlertKind.pendingHandover => BariBizColors.omborOrange,
    TodayAlertKind.low => BariBizColors.omborOrange,
    TodayAlertKind.expiring => BariBizColors.warning,
  };

  Widget _statCard() {
    final c = widget.controller;
    const label = TextStyle(
      color: Color(0xFF94A3B8),
      fontSize: 10.5,
      fontWeight: FontWeight.w800,
      letterSpacing: 0.6,
    );
    final t = _today;
    final rep = _report;
    final approx = _loadedOnce && _error == null && rep == null;
    return Container(
      key: const Key('today-card'),
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(
        color: BariBizColors.obsidian,
        borderRadius: BorderRadius.circular(18),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Text('BUGUN SAVDO', style: label),
              if (approx) ...[
                const SizedBox(width: 8),
                const Text(
                  'taxminiy',
                  key: Key('today-approx'),
                  style: TextStyle(
                    color: Color(0xFFFBBF24),
                    fontSize: 10.5,
                    fontWeight: FontWeight.w800,
                  ),
                ),
              ],
              const Spacer(),
              Container(
                width: 8,
                height: 8,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: c.isOnline
                      ? BariBizColors.kassaEmerald
                      : BariBizColors.omborOrange,
                ),
              ),
            ],
          ),
          const SizedBox(height: 4),
          if (_error != null)
            Text(
              _error!,
              key: const Key('today-error'),
              style: const TextStyle(
                color: Color(0xFFFCA5A5),
                fontSize: 13,
                fontWeight: FontWeight.w700,
              ),
            )
          else ...[
            Text(
              "${formatUzs(t.sales)} so'm",
              key: const Key('today-sales'),
              style: _tabular.copyWith(
                color: Colors.white,
                fontSize: 30,
                fontWeight: FontWeight.w900,
              ),
            ),
            const SizedBox(height: 2),
            Text(
              '${t.salesCount} ta chek',
              key: const Key('today-count'),
              style: const TextStyle(
                color: Color(0xFFCBD5E1),
                fontSize: 13,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 12),
            Row(
              children: [
                Expanded(
                  child: _miniStat(
                    'FOYDA',
                    formatSignedUzs(t.profit),
                    BariBizColors.kassaEmerald,
                    const Key('today-profit'),
                  ),
                ),
                Expanded(
                  child: _miniStat(
                    'OCHIQ SMENA',
                    t.openShifts == 0
                        ? 'yopiq'
                        : "${t.openShifts} ta • ${formatUzs(t.cashInDrawers)} so'm",
                    Colors.white,
                    const Key('today-open'),
                  ),
                ),
              ],
            ),
            if (rep != null) ..._reportDetails(rep),
          ],
          if (_loading) ...[
            const SizedBox(height: 10),
            const LinearProgressIndicator(minHeight: 3),
          ],
        ],
      ),
    );
  }

  /// Refunds, cash / card / nasiya split, per-kassa lines and the missing-cost note.
  List<Widget> _reportDetails(TodayReport r) {
    const small = TextStyle(
      color: Color(0xFFCBD5E1),
      fontSize: 12.5,
      fontWeight: FontWeight.w600,
    );
    final note = costMissingNote(r.costMissingLines);
    return [
      const SizedBox(height: 12),
      Row(
        children: [
          Expanded(
            child: _miniStat(
              'NAQD',
              formatUzs(r.cashTotal),
              Colors.white,
              const Key('today-cash'),
            ),
          ),
          Expanded(
            child: _miniStat(
              'KARTA',
              formatUzs(r.cardTotal),
              Colors.white,
              const Key('today-card'),
            ),
          ),
          // Nasiya module off: the tile is hidden (still shown when today has nasiya sales).
          if (widget.controller.hasModule('nasiya') || r.nasiyaTotal != 0)
            Expanded(
              child: _miniStat(
                'NASIYA',
                formatUzs(r.nasiyaTotal),
                Colors.white,
                const Key('today-nasiya'),
              ),
            ),
        ],
      ),
      if (r.refundCount > 0 || r.refunds > 0) ...[
        const SizedBox(height: 8),
        Text(
          "Qaytarilgan: ${formatUzs(r.refunds)} so'm (${r.refundCount} ta)",
          key: const Key('today-refunds'),
          style: small,
        ),
      ],
      for (final k in r.byKassa) ...[
        const SizedBox(height: 6),
        Text(
          "Kassa ${k.kassaNo}: ${k.receipts} ta chek, ${formatUzs(k.salesTotal)} so'm",
          key: Key('today-kassa-${k.kassaNo}'),
          style: small,
        ),
      ],
      if (note != null) ...[
        const SizedBox(height: 8),
        Text(
          note,
          key: const Key('today-cost-missing'),
          style: const TextStyle(
            color: Color(0xFFFBBF24),
            fontSize: 12,
            fontWeight: FontWeight.w700,
          ),
        ),
      ],
    ];
  }

  Widget _miniStat(String title, String value, Color color, Key key) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          title,
          style: const TextStyle(
            color: Color(0xFF94A3B8),
            fontSize: 10,
            fontWeight: FontWeight.w800,
            letterSpacing: 0.5,
          ),
        ),
        const SizedBox(height: 2),
        Text(
          value,
          key: key,
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
          style: _tabular.copyWith(
            color: color,
            fontSize: 14,
            fontWeight: FontWeight.w800,
          ),
        ),
      ],
    );
  }

  Widget _chip(TodayAlert a) {
    final color = _alertColor(a.kind);
    return Material(
      color: color.withValues(alpha: 0.12),
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        key: Key('today-alert-${a.kind.name}'),
        borderRadius: BorderRadius.circular(14),
        onTap: () => widget.onJump(a.kind),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 11),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(14),
            border: Border.all(color: color.withValues(alpha: 0.5)),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                '${a.count}',
                style: _tabular.copyWith(
                  fontSize: 16,
                  fontWeight: FontWeight.w900,
                  color: color,
                ),
              ),
              const SizedBox(width: 8),
              Text(
                a.label,
                style: const TextStyle(
                  fontSize: 12.5,
                  fontWeight: FontWeight.w800,
                ),
              ),
              const SizedBox(width: 2),
              Icon(Icons.chevron_right_rounded, size: 18, color: color),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final alerts = _alerts();
    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 54,
        title: Text(
          c.storeName,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w900),
        ),
        actions: [
          IconButton(
            tooltip: 'Yangilash',
            onPressed: _loading ? null : refresh,
            icon: const Icon(Icons.refresh_rounded),
          ),
        ],
      ),
      body: RefreshIndicator(
        color: BariBizColors.omborOrange,
        onRefresh: () async {
          unawaited(c.syncAll(silent: true));
          await refresh();
        },
        child: ListView(
          padding: const EdgeInsets.fromLTRB(14, 4, 14, 24),
          children: [
            FailedEventsBanner(
              controller: c,
              onView: () => widget.onJump(TodayAlertKind.rejectedSync),
            ),
            const SizedBox(height: 10),
            _statCard(),
            const SizedBox(height: 14),
            if (alerts.isNotEmpty) ...[
              const Text(
                "E'TIBOR TALAB QILADI",
                style: TextStyle(
                  fontSize: 11,
                  fontWeight: FontWeight.w800,
                  letterSpacing: 0.6,
                ),
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [for (final a in alerts) _chip(a)],
              ),
            ] else if (_loadedOnce)
              Container(
                key: const Key('today-all-ok'),
                padding: const EdgeInsets.all(14),
                decoration: BoxDecoration(
                  color: BariBizColors.kassaEmerald.withValues(alpha: 0.12),
                  borderRadius: BorderRadius.circular(14),
                ),
                child: const Text(
                  "Hammasi joyida: e'tibor talab qiladigan narsa yo'q",
                  style: TextStyle(fontWeight: FontWeight.w800),
                ),
              ),
          ],
        ),
      ),
    );
  }
}
