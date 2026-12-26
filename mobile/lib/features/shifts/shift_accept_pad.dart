import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/services/shifts_api.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../core/utils/today_summary.dart' show needsExtraConfirm;
import '../analytics/analytics_format.dart' show fmtSom;

/// Opens the quick "Qabul qilish" number pad of a closed shift waiting for the handover. Completes with
/// true when the shift was changed (accepted, or the server says it already was), so the list refreshes.
Future<bool?> showShiftAcceptPad(
  BuildContext context,
  ShiftsSource source,
  ShiftView shift,
) {
  return showModalBottomSheet<bool>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    showDragHandle: true,
    builder: (_) => ShiftAcceptPad(source: source, shift: shift),
  );
}

/// Number pad + ONE confirm. The owner counts the drawer himself: the cashier's count is NOT shown
/// (blind recount). Only when the entered amount is far from the cashier's count, one extra tap is asked.
class ShiftAcceptPad extends StatefulWidget {
  const ShiftAcceptPad({super.key, required this.source, required this.shift});

  final ShiftsSource source;
  final ShiftView shift;

  @override
  State<ShiftAcceptPad> createState() => _ShiftAcceptPadState();
}

class _ShiftAcceptPadState extends State<ShiftAcceptPad> {
  String _digits = '';
  bool _warned = false;
  bool _busy = false;
  bool _changed = false;
  String? _error;

  ShiftView get _s => widget.shift;
  int? get _entered => _digits.isEmpty ? null : int.tryParse(_digits);

  /// What the entered amount is compared with: the cashier's count, else the expected cash.
  int get _reference => _s.counted ? _s.actualCash : _s.expectedCash;

  void _press(String d) {
    if (_busy) return;
    if (_digits.length + d.length > 11) return;
    // No leading zeros ("0" then "5" is "5"; "00" on an empty field stays empty).
    final next = _digits + d;
    var clean = next.replaceFirst(RegExp(r'^0+'), '');
    // An explicit zero ("the drawer is empty") stays as a single 0.
    if (clean.isEmpty && next.isNotEmpty) clean = '0';
    HapticFeedback.selectionClick();
    setState(() {
      _digits = clean;
      _warned = false;
      _error = null;
    });
  }

  void _back() {
    if (_busy || _digits.isEmpty) return;
    setState(() {
      _digits = _digits.substring(0, _digits.length - 1);
      _warned = false;
      _error = null;
    });
  }

  Future<void> _confirm() async {
    final v = _entered;
    if (v == null) {
      setState(() => _error = "Sanalgan pulni kiriting (bo'sh bo'lsa 0 bosing)");
      return;
    }
    if (!_warned && needsExtraConfirm(v, _reference)) {
      setState(() => _warned = true);
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    final r = await widget.source.acceptHandover(_s.id, v);
    if (!mounted) return;
    if (r.ok) {
      Navigator.of(context).pop(true);
      return;
    }
    setState(() {
      _busy = false;
      _error = r.message;
      if (r.error == ShiftsError.conflict) _changed = true;
    });
  }

  Widget _key(String label, {VoidCallback? onTap, Key? key, IconData? icon}) {
    return Expanded(
      child: Padding(
        padding: const EdgeInsets.all(4),
        child: SizedBox(
          height: 54,
          child: Material(
            color: Theme.of(context).colorScheme.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(14),
            child: InkWell(
              key: key,
              borderRadius: BorderRadius.circular(14),
              onTap: onTap,
              child: Center(
                child: icon != null
                    ? Icon(icon, size: 24)
                    : Text(
                        label,
                        style: const TextStyle(
                          fontSize: 22,
                          fontWeight: FontWeight.w800,
                        ),
                      ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _row(List<String> labels) => Row(
    children: [
      for (final l in labels) _key(l, key: Key('pad-$l'), onTap: () => _press(l)),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final v = _entered;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) Navigator.of(context).pop(_changed);
      },
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'Smena #${_s.shiftNumber}  ${_s.cashierName}',
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w900),
            ),
            const SizedBox(height: 2),
            Text(
              "Kassadagi pulni o'zingiz sanab kiriting",
              style: TextStyle(fontSize: 12.5, color: muted),
            ),
            const SizedBox(height: 10),
            Container(
              alignment: Alignment.center,
              padding: const EdgeInsets.symmetric(vertical: 12),
              decoration: BoxDecoration(
                color: BariBizColors.omborOrange.withValues(alpha: 0.08),
                borderRadius: BorderRadius.circular(14),
                border: Border.all(
                  color: BariBizColors.omborOrange.withValues(alpha: 0.5),
                ),
              ),
              child: Text(
                "${formatUzs(v ?? 0)} so'm",
                key: const Key('pad-display'),
                style: const TextStyle(
                  fontSize: 28,
                  fontWeight: FontWeight.w900,
                  fontFeatures: [FontFeature.tabularFigures()],
                ),
              ),
            ),
            if (_warned) ...[
              const SizedBox(height: 8),
              Text(
                "Farq katta: kassir ${fmtSom(_reference)} dedi, siz ${fmtSom(v ?? 0)} kiritdingiz. "
                "To'g'riligiga ishonsangiz, yana bir bosing.",
                key: const Key('pad-warning'),
                style: const TextStyle(
                  color: BariBizColors.warning,
                  fontWeight: FontWeight.w700,
                  fontSize: 12.5,
                ),
              ),
            ],
            if (_error != null) ...[
              const SizedBox(height: 8),
              Text(
                _error!,
                key: const Key('pad-error'),
                style: const TextStyle(
                  color: BariBizColors.danger,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ],
            const SizedBox(height: 8),
            _row(['1', '2', '3']),
            _row(['4', '5', '6']),
            _row(['7', '8', '9']),
            Row(
              children: [
                _key('00', key: const Key('pad-00'), onTap: () => _press('00')),
                _key('0', key: const Key('pad-0'), onTap: () => _press('0')),
                _key(
                  '',
                  key: const Key('pad-back'),
                  icon: Icons.backspace_outlined,
                  onTap: _back,
                ),
              ],
            ),
            const SizedBox(height: 10),
            FilledButton(
              key: const Key('pad-confirm'),
              style: FilledButton.styleFrom(
                backgroundColor: _warned
                    ? BariBizColors.warning
                    : BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(52),
              ),
              onPressed: _busy ? null : _confirm,
              child: _busy
                  ? const SizedBox(
                      width: 22,
                      height: 22,
                      child: CircularProgressIndicator(
                        strokeWidth: 2.5,
                        color: Colors.white,
                      ),
                    )
                  : Text(
                      _warned ? 'BARIBIR QABUL QILISH' : 'QABUL QILDIM',
                      style: const TextStyle(fontWeight: FontWeight.w900),
                    ),
            ),
          ],
        ),
      ),
    );
  }
}
