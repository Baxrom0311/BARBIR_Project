import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/services/shifts_api.dart';
import '../../core/theme/app_theme.dart';
import '../analytics/analytics_format.dart' show fmtSom;
import '../analytics/analytics_widgets.dart' show cardDecoration;
import 'shifts_format.dart';
import 'shifts_screen.dart' show CashDiffText;

const _tabular = TextStyle(fontFeatures: [FontFeature.tabularFigures()]);

/// Opens the shift detail. Completes with true when the shift was changed (handover accepted),
/// so the caller refreshes the list and the summary.
Future<bool?> showShiftDetailSheet(
  BuildContext context,
  ShiftsSource source,
  ShiftView shift,
) {
  return showModalBottomSheet<bool>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    showDragHandle: true,
    builder: (_) => ShiftDetailSheet(source: source, summary: shift),
  );
}

class ShiftDetailSheet extends StatefulWidget {
  const ShiftDetailSheet({
    super.key,
    required this.source,
    required this.summary,
  });
  final ShiftsSource source;
  final ShiftView summary;

  @override
  State<ShiftDetailSheet> createState() => _ShiftDetailSheetState();
}

class _ShiftDetailSheetState extends State<ShiftDetailSheet> {
  ShiftView? _shift;
  String? _loadError;
  bool _loading = true;
  bool _changed = false;

  final _cashCtl = TextEditingController();
  bool _accepting = false;
  String? _acceptError;

  ShiftView get _view => _shift ?? widget.summary;

  @override
  void initState() {
    super.initState();
    _prefill(widget.summary);
    unawaited(_load());
  }

  @override
  void dispose() {
    _cashCtl.dispose();
    super.dispose();
  }

  /// The cashier's counted amount; empty when nobody counted the drawer.
  void _prefill(ShiftView s) {
    if (s.counted) _cashCtl.text = '${s.actualCash}';
  }

  Future<void> _load() async {
    final r = await widget.source.fetchShiftDetail(widget.summary.id);
    if (!mounted) return;
    setState(() {
      _loading = false;
      if (r.ok) {
        _shift = r.value;
        if (_cashCtl.text.isEmpty) _prefill(r.value!);
      } else {
        _loadError = r.message;
      }
    });
  }

  int? get _entered {
    final digits = _cashCtl.text.replaceAll(RegExp(r'\s'), '');
    if (digits.isEmpty) return null;
    return int.tryParse(digits);
  }

  Future<void> _accept() async {
    final v = _entered;
    if (v == null || v < 0) {
      setState(
        () => _acceptError = "Sanalgan pulni kiriting (0 yoki undan ko'p)",
      );
      return;
    }
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Pulni qabul qilish'),
        content: Text(
          "${fmtSom(v)} qabul qilinganini tasdiqlaysizmi? Qabul qilingan smena qayta o'zgarmaydi.",
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: const Text('Bekor'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Tasdiqlash'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    setState(() {
      _accepting = true;
      _acceptError = null;
    });
    final r = await widget.source.acceptHandover(_view.id, v);
    if (!mounted) return;
    if (r.ok) {
      setState(() {
        _accepting = false;
        _changed = true;
        _shift = r.value;
      });
      Navigator.of(context).pop(true);
    } else {
      setState(() {
        _accepting = false;
        _acceptError = r.message;
        // 409: someone else already accepted or the shift changed; the list needs a refresh.
        if (r.error == ShiftsError.conflict) _changed = true;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = _view;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) Navigator.of(context).pop(_changed);
      },
      child: Padding(
        padding: EdgeInsets.only(
          bottom: MediaQuery.of(context).viewInsets.bottom,
        ),
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                'Smena #${s.shiftNumber}',
                style: const TextStyle(
                  fontSize: 20,
                  fontWeight: FontWeight.w900,
                ),
              ),
              const SizedBox(height: 2),
              Text(
                '${s.cashierName} · ${kassaLabel(s.kassaNo)}',
                style: TextStyle(color: muted),
              ),
              Text(
                'Ochildi: ${fmtShiftTime(s.openedAt)}   Yopildi: ${fmtShiftTime(s.closedAt)}',
                style: _tabular.copyWith(fontSize: 12.5, color: muted),
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 4,
                children: [
                  for (final b in shiftBadges(s))
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8,
                        vertical: 2,
                      ),
                      decoration: BoxDecoration(
                        color: b.color.withValues(alpha: 0.14),
                        borderRadius: BorderRadius.circular(20),
                      ),
                      child: Text(
                        b.label,
                        style: TextStyle(
                          fontSize: 11,
                          fontWeight: FontWeight.w800,
                          color: b.color,
                        ),
                      ),
                    ),
                ],
              ),
              if (_loading)
                const Padding(
                  padding: EdgeInsets.only(top: 8),
                  child: LinearProgressIndicator(minHeight: 3),
                ),
              if (_loadError != null)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Text(
                    _loadError!,
                    style: const TextStyle(color: Colors.redAccent),
                  ),
                ),
              const SizedBox(height: 12),
              _section('Sotuvlar', [
                _kv('Naqd', fmtSom(s.cashSales)),
                _kv('Karta', fmtSom(s.cardSales)),
                _kv('Nasiya', fmtSom(s.debtSales)),
                _kv('Jami', fmtSom(s.revenue), bold: true),
                _kv('Cheklar soni', '${s.salesCount}'),
                _kv('Qaytarishlar', fmtSom(s.refunds)),
              ]),
              const SizedBox(height: 10),
              _section('Kassa', [
                _kv('Boshlang\'ich naqd', fmtSom(s.openingCash)),
                _kv('Kutilgan naqd', fmtSom(s.expectedCash)),
                if (s.isClosed && s.counted)
                  _kv('Kassir sanagan', fmtSom(s.actualCash)),
                _kvWidget('Farq', CashDiffText(s, fontSize: 14)),
                if (s.cashDiffReason.isNotEmpty)
                  _kv('Farq sababi', s.cashDiffReason),
                if (s.isAccepted) ...[
                  _kv(
                    'Egasi qabul qilgan',
                    fmtSom(s.handoverCash ?? 0),
                    bold: true,
                  ),
                  _kv('Qabul vaqti', fmtShiftTime(s.handoverAt)),
                  if (s.handoverBy.isNotEmpty) _kv('Qabul qildi', s.handoverBy),
                ],
              ]),
              if (s.isClosed) ...[
                const SizedBox(height: 10),
                _section('Yopilishi', [
                  _kv(
                    'Kim yopdi',
                    s.closedBy.isEmpty ? s.cashierName : s.closedBy,
                  ),
                  _kv('Qanday', closeKindLabel(s.closeKind)),
                ]),
              ],
              const SizedBox(height: 10),
              _cashOps(s),
              if (s.isPending) ...[const SizedBox(height: 14), _acceptForm(s)],
            ],
          ),
        ),
      ),
    );
  }

  Widget _section(String title, List<Widget> rows) => Container(
    padding: const EdgeInsets.all(12),
    decoration: cardDecoration(context),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          title,
          style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w900),
        ),
        const SizedBox(height: 6),
        ...rows,
      ],
    ),
  );

  Widget _kv(String k, String v, {bool bold = false}) => _kvWidget(
    k,
    Text(
      v,
      textAlign: TextAlign.end,
      style: _tabular.copyWith(
        fontSize: 14,
        fontWeight: bold ? FontWeight.w900 : FontWeight.w600,
      ),
    ),
  );

  Widget _kvWidget(String k, Widget v) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 3),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          child: Text(
            k,
            style: TextStyle(
              fontSize: 13.5,
              color: Theme.of(context).colorScheme.onSurfaceVariant,
            ),
          ),
        ),
        Flexible(child: v),
      ],
    ),
  );

  Widget _cashOps(ShiftView s) {
    final ops = s.cashOps;
    return _section('Kassa amallari', [
      if (ops.isEmpty)
        Text(
          _loading ? 'Yuklanmoqda…' : "Kassa amallari yo'q",
          style: TextStyle(
            fontSize: 13,
            color: Theme.of(context).colorScheme.onSurfaceVariant,
          ),
        ),
      for (final o in ops)
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 4),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      o.reason.isEmpty
                          ? cashOpLabel(o.kind)
                          : '${cashOpLabel(o.kind)}: ${o.reason}',
                      style: const TextStyle(
                        fontSize: 13.5,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    Text(
                      '${fmtShiftTime(o.createdAt)}${o.createdBy.isEmpty ? '' : ' · ${o.createdBy}'}',
                      style: TextStyle(
                        fontSize: 11.5,
                        color: Theme.of(context).colorScheme.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              Text(
                '${o.isOutgoing ? '-' : '+'}${fmtSom(o.amount)}',
                style: _tabular.copyWith(
                  fontSize: 14,
                  fontWeight: FontWeight.w800,
                  color: o.isOutgoing
                      ? BariBizColors.danger
                      : BariBizColors.kassaEmerald,
                ),
              ),
            ],
          ),
        ),
    ]);
  }

  Widget _acceptForm(ShiftView s) => Container(
    padding: const EdgeInsets.all(12),
    decoration: BoxDecoration(
      color: BariBizColors.omborOrange.withValues(alpha: 0.08),
      borderRadius: BorderRadius.circular(16),
      border: Border.all(
        color: BariBizColors.omborOrange.withValues(alpha: 0.5),
      ),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Text(
          'Pulni qabul qilish',
          style: TextStyle(fontSize: 14, fontWeight: FontWeight.w900),
        ),
        const SizedBox(height: 4),
        Text(
          s.counted
              ? "Kassir ${fmtSom(s.actualCash)} sanagan. O'zingiz sanagan summani kiriting."
              : "Bu smena sanalmagan. O'zingiz sanagan summani kiriting.",
          style: TextStyle(
            fontSize: 12.5,
            color: Theme.of(context).colorScheme.onSurfaceVariant,
          ),
        ),
        const SizedBox(height: 8),
        TextField(
          controller: _cashCtl,
          enabled: !_accepting,
          keyboardType: TextInputType.number,
          inputFormatters: [FilteringTextInputFormatter.digitsOnly],
          decoration: const InputDecoration(
            labelText: "Sanalgan naqd pul (so'm)",
            border: OutlineInputBorder(),
            isDense: true,
          ),
          onChanged: (_) {
            if (_acceptError != null) setState(() => _acceptError = null);
          },
        ),
        if (_acceptError != null)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(
              _acceptError!,
              style: const TextStyle(
                color: BariBizColors.danger,
                fontWeight: FontWeight.w700,
              ),
            ),
          ),
        const SizedBox(height: 10),
        SizedBox(
          width: double.infinity,
          child: FilledButton(
            onPressed: _accepting ? null : _accept,
            style: FilledButton.styleFrom(
              backgroundColor: BariBizColors.omborOrange,
              minimumSize: const Size.fromHeight(46),
            ),
            child: _accepting
                ? const SizedBox(
                    width: 20,
                    height: 20,
                    child: CircularProgressIndicator(
                      strokeWidth: 2.5,
                      color: Colors.white,
                    ),
                  )
                : const Text('Qabul qildim'),
          ),
        ),
      ],
    ),
  );
}
