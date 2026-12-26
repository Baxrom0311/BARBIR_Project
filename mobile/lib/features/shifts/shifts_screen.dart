import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/services/shifts_api.dart';
import '../../core/theme/app_theme.dart';
import '../analytics/analytics_format.dart' show fmtSom;
import '../analytics/analytics_widgets.dart' show cardDecoration;
import 'shift_accept_pad.dart';
import 'shift_detail_sheet.dart';
import 'shifts_format.dart';

const _tabular = TextStyle(fontFeatures: [FontFeature.tabularFigures()]);

/// "Smenalar" tab: the owner's view of every cashier shift, with the handover (cash acceptance) flow.
class ShiftsScreen extends StatefulWidget {
  const ShiftsScreen({super.key, required this.source});
  final ShiftsSource source;

  @override
  State<ShiftsScreen> createState() => ShiftsScreenState();
}

class ShiftsScreenState extends State<ShiftsScreen> {
  bool _loadedOnce = false;
  bool _loading = false;
  String? _error;
  String? _filter; // status query value, null = all
  List<ShiftView> _shifts = const [];
  String? _nextCursor;
  ShiftsSummary? _summary;

  /// Called by the shell when the tab becomes visible: loads on first view only.
  void ensureLoaded() {
    if (_loadedOnce) return;
    _loadedOnce = true;
    unawaited(refresh());
  }

  Future<void> refresh() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    final results = await Future.wait<Object>([
      widget.source.fetchShifts(status: _filter),
      widget.source.fetchShiftsSummary(),
    ]);
    if (!mounted) return;
    final list = results[0] as ShiftsResult<ShiftsPage>;
    final sum = results[1] as ShiftsResult<ShiftsSummary>;
    setState(() {
      _loading = false;
      if (list.ok) {
        _shifts = list.value!.shifts;
        _nextCursor = list.value!.nextCursor;
      } else {
        _error = list.message;
        _shifts = const [];
        _nextCursor = null;
      }
      // A failed summary only hides the banner; the list is what matters.
      if (sum.ok) _summary = sum.value;
    });
  }

  Future<void> _loadMore() async {
    final cursor = _nextCursor;
    if (cursor == null || _loading) return;
    setState(() => _loading = true);
    final r = await widget.source.fetchShifts(status: _filter, cursor: cursor);
    if (!mounted) return;
    setState(() {
      _loading = false;
      if (r.ok) {
        _shifts = [..._shifts, ...r.value!.shifts];
        _nextCursor = r.value!.nextCursor;
      } else {
        _error = r.message;
      }
    });
  }

  void _setFilter(String? f) {
    if (_filter == f) return;
    setState(() => _filter = f);
    unawaited(refresh());
  }

  /// Opens the list on [f] (a dashboard chip): same as tapping that filter, even before the tab was visited.
  void jumpToFilter(String? f) {
    _loadedOnce = true;
    setState(() => _filter = f);
    unawaited(refresh());
  }

  Future<void> _accept(ShiftView s) async {
    final changed = await showShiftAcceptPad(context, widget.source, s);
    if (changed == true && mounted) await refresh();
  }

  Future<void> _open(ShiftView s) async {
    final changed = await showShiftDetailSheet(context, widget.source, s);
    if (changed == true && mounted) await refresh();
  }

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      bottom: false,
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 8, 4),
            child: Row(
              children: [
                const Expanded(
                  child: Text(
                    'Smenalar',
                    style: TextStyle(fontSize: 22, fontWeight: FontWeight.w900),
                  ),
                ),
                IconButton(
                  tooltip: 'Yangilash',
                  onPressed: _loading ? null : refresh,
                  icon: const Icon(Icons.refresh_rounded),
                ),
              ],
            ),
          ),
          SizedBox(
            height: 44,
            child: ListView(
              scrollDirection: Axis.horizontal,
              padding: const EdgeInsets.symmetric(horizontal: 12),
              children: [
                for (final f in kShiftFilters)
                  Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 4),
                    child: ChoiceChip(
                      selected: _filter == f.status,
                      label: Text(f.label),
                      onSelected: (_) => _setFilter(f.status),
                    ),
                  ),
                if (_filter == 'attention')
                  Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 4),
                    child: ChoiceChip(
                      selected: true,
                      label: const Text("Katta farq"),
                      onSelected: (_) {},
                    ),
                  ),
              ],
            ),
          ),
          if (_loading) const LinearProgressIndicator(minHeight: 3),
          Expanded(child: _body()),
        ],
      ),
    );
  }

  Widget _body() {
    if (!_loadedOnce) return const SizedBox.shrink();
    if (_error != null && _shifts.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(_error!, textAlign: TextAlign.center),
              const SizedBox(height: 10),
              OutlinedButton(
                onPressed: refresh,
                child: const Text('Qayta urinish'),
              ),
            ],
          ),
        ),
      );
    }
    final sum = _summary;
    return RefreshIndicator(
      onRefresh: refresh,
      child: ListView(
        padding: const EdgeInsets.fromLTRB(16, 6, 16, 24),
        children: [
          if (sum != null && !sum.isQuiet)
            _SummaryBanner(summary: sum, onFilter: _setFilter),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Text(
                _error!,
                style: const TextStyle(color: Colors.redAccent),
              ),
            ),
          if (_shifts.isEmpty && !_loading)
            Container(
              padding: const EdgeInsets.all(16),
              decoration: cardDecoration(context),
              child: Text(
                'Smena topilmadi.',
                style: TextStyle(
                  color: Theme.of(context).colorScheme.onSurfaceVariant,
                ),
              ),
            ),
          for (final s in _shifts) ...[
            _ShiftRow(
              shift: s,
              onTap: () => _open(s),
              onAccept: s.isPending ? () => _accept(s) : null,
            ),
            const SizedBox(height: 8),
          ],
          if (_nextCursor != null)
            Center(
              child: TextButton(
                onPressed: _loading ? null : _loadMore,
                child: const Text("Yana ko'rsatish"),
              ),
            ),
        ],
      ),
    );
  }
}

class _SummaryBanner extends StatelessWidget {
  const _SummaryBanner({required this.summary, required this.onFilter});
  final ShiftsSummary summary;
  final void Function(String? status) onFilter;

  @override
  Widget build(BuildContext context) {
    final s = summary;
    Widget item(String text, Color color, String? filter) => Padding(
      padding: const EdgeInsets.only(bottom: 4),
      child: InkWell(
        borderRadius: BorderRadius.circular(10),
        onTap: () => onFilter(filter),
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 4),
          child: Row(
            children: [
              Icon(Icons.circle, size: 10, color: color),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  text,
                  style: const TextStyle(fontWeight: FontWeight.w700),
                ),
              ),
              const Icon(Icons.chevron_right_rounded, size: 20),
            ],
          ),
        ),
      ),
    );
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.fromLTRB(12, 8, 8, 4),
      decoration: BoxDecoration(
        color: BariBizColors.warning.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(16),
        border: Border.all(color: BariBizColors.warning.withValues(alpha: 0.5)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Padding(
            padding: EdgeInsets.only(left: 4, bottom: 2),
            child: Text(
              "E'tibor talab qiladi",
              style: TextStyle(fontSize: 12, fontWeight: FontWeight.w800),
            ),
          ),
          if (s.pendingHandover > 0)
            item(
              '${s.pendingHandover} ta smena topshirilmagan',
              BariBizColors.omborOrange,
              'pending',
            ),
          if (s.forgottenOpen > 0)
            item(
              '${s.forgottenOpen} ta smena unutilib ochiq qolgan',
              BariBizColors.danger,
              'forgotten',
            ),
          if (s.bigDiff > 0)
            item(
              "${s.bigDiff} ta smenada katta farq (${fmtSom(s.bigDiffThreshold)} dan ko'p)",
              BariBizColors.info,
              'attention',
            ),
        ],
      ),
    );
  }
}

class _Badge extends StatelessWidget {
  const _Badge(this.label, this.color);
  final String label;
  final Color color;
  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
    decoration: BoxDecoration(
      color: color.withValues(alpha: 0.14),
      borderRadius: BorderRadius.circular(20),
    ),
    child: Text(
      label,
      style: TextStyle(
        fontSize: 10.5,
        fontWeight: FontWeight.w800,
        color: color,
      ),
    ),
  );
}

/// Cash difference with its KAM / ORTIQ / MOS word; "sanalmagan" when nobody counted the drawer.
class CashDiffText extends StatelessWidget {
  const CashDiffText(this.shift, {super.key, this.fontSize = 12.5});
  final ShiftView shift;
  final double fontSize;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    if (shift.isOpen) {
      return Text(
        'Farq: —',
        style: TextStyle(fontSize: fontSize, color: muted),
      );
    }
    if (!shift.counted) {
      return Text(
        'Sanalmagan',
        style: TextStyle(
          fontSize: fontSize,
          color: muted,
          fontWeight: FontWeight.w700,
        ),
      );
    }
    final d = shift.cashDiff;
    final c = diffColor(d);
    final amount = d == 0 ? '' : ' ${fmtSom(d.abs())}';
    return Text(
      '${diffLabel(d)}$amount',
      style: _tabular.copyWith(
        fontSize: fontSize,
        fontWeight: FontWeight.w800,
        color: c,
      ),
    );
  }
}

class _ShiftRow extends StatelessWidget {
  const _ShiftRow({required this.shift, required this.onTap, this.onAccept});
  final ShiftView shift;
  final VoidCallback onTap;

  /// Quick handover (number pad); null when the shift is not waiting for the owner.
  final VoidCallback? onAccept;

  @override
  Widget build(BuildContext context) {
    final s = shift;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return Material(
      color: Colors.transparent,
      child: InkWell(
        borderRadius: BorderRadius.circular(16),
        onTap: onTap,
        child: Ink(
          padding: const EdgeInsets.all(12),
          decoration: cardDecoration(context),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      '#${s.shiftNumber}  ${s.cashierName}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 15.5,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                  ),
                  Text(
                    kassaLabel(s.kassaNo),
                    style: TextStyle(fontSize: 12, color: muted),
                  ),
                ],
              ),
              const SizedBox(height: 2),
              Text(
                fmtShiftPeriod(s),
                style: _tabular.copyWith(fontSize: 12, color: muted),
              ),
              const SizedBox(height: 8),
              Row(
                children: [
                  Expanded(
                    child: Text(
                      "${s.salesCount} ta chek · ${fmtSom(s.revenue)}",
                      style: _tabular.copyWith(
                        fontSize: 13,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                  CashDiffText(s),
                ],
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 4,
                children: [
                  for (final b in shiftBadges(s)) _Badge(b.label, b.color),
                ],
              ),
              if (onAccept != null) ...[
                const SizedBox(height: 8),
                SizedBox(
                  width: double.infinity,
                  child: FilledButton.icon(
                    key: Key('accept-inline-${s.id}'),
                    style: FilledButton.styleFrom(
                      backgroundColor: BariBizColors.omborOrange,
                      foregroundColor: Colors.white,
                      minimumSize: const Size.fromHeight(44),
                    ),
                    onPressed: onAccept,
                    icon: const Icon(Icons.payments_outlined, size: 20),
                    label: const Text(
                      'Qabul qilish',
                      style: TextStyle(fontWeight: FontWeight.w800),
                    ),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
