import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../theme/app_theme.dart';
import '../utils/qty_math.dart';

/// Big thumb-friendly quantity control: `[-]  7  [+]` with quick-add chips (`+1 +6 +12`).
/// Tapping the number opens a small number dialog for an exact value. Replaces the system keyboard
/// sheets for Blok and Dona entry.
///
/// Widget keys (for tests): `<keyPrefix>-minus`, `<keyPrefix>-plus`, `<keyPrefix>-value`,
/// `<keyPrefix>-chip-<n>`.
class QtyStepper extends StatelessWidget {
  const QtyStepper({
    super.key,
    required this.keyPrefix,
    required this.label,
    required this.value,
    required this.onChanged,
    this.chips = const [],
    this.max = kMaxStepperQty,
  });

  final String keyPrefix;
  final String label;
  final int value;
  final ValueChanged<int> onChanged;

  /// Quick-add amounts shown under the stepper.
  final List<int> chips;
  final int max;

  Future<void> _typeValue(BuildContext context) async {
    final ctrl = TextEditingController(text: value == 0 ? '' : '$value');
    final result = await showDialog<int>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(label),
        content: TextField(
          key: Key('$keyPrefix-input'),
          controller: ctrl,
          autofocus: true,
          keyboardType: TextInputType.number,
          inputFormatters: [
            FilteringTextInputFormatter.digitsOnly,
            LengthLimitingTextInputFormatter(6),
          ],
          onSubmitted: (v) => Navigator.of(ctx).pop(int.tryParse(v) ?? 0),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Bekor'),
          ),
          FilledButton(
            onPressed: () =>
                Navigator.of(ctx).pop(int.tryParse(ctrl.text) ?? 0),
            child: const Text('OK'),
          ),
        ],
      ),
    );
    ctrl.dispose();
    if (result != null) onChanged(stepQty(0, result, max: max));
  }

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final surface = Theme.of(context).colorScheme.surfaceContainerHigh;
    Widget stepButton(Key k, IconData icon, VoidCallback? onTap) => SizedBox(
      width: 56,
      height: 56,
      child: Material(
        color: surface,
        borderRadius: BorderRadius.circular(14),
        child: InkWell(
          key: k,
          borderRadius: BorderRadius.circular(14),
          onTap: onTap,
          child: Icon(icon, size: 28),
        ),
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          label,
          style: TextStyle(
            fontSize: 12,
            fontWeight: FontWeight.w700,
            color: muted,
          ),
        ),
        const SizedBox(height: 4),
        Row(
          children: [
            stepButton(
              Key('$keyPrefix-minus'),
              Icons.remove_rounded,
              value > 0 ? () => onChanged(stepQty(value, -1, max: max)) : null,
            ),
            Expanded(
              child: InkWell(
                key: Key('$keyPrefix-value'),
                borderRadius: BorderRadius.circular(12),
                onTap: () => _typeValue(context),
                child: Container(
                  height: 56,
                  alignment: Alignment.center,
                  child: Text(
                    '$value',
                    style: const TextStyle(
                      fontSize: 26,
                      fontWeight: FontWeight.w900,
                      fontFeatures: [FontFeature.tabularFigures()],
                    ),
                  ),
                ),
              ),
            ),
            stepButton(
              Key('$keyPrefix-plus'),
              Icons.add_rounded,
              value < max ? () => onChanged(stepQty(value, 1, max: max)) : null,
            ),
          ],
        ),
        if (chips.isNotEmpty) ...[
          const SizedBox(height: 6),
          Wrap(
            alignment: WrapAlignment.center,
            spacing: 8,
            children: [
              for (final n in chips)
                ActionChip(
                  key: Key('$keyPrefix-chip-$n'),
                  label: Text(
                    '+$n',
                    style: const TextStyle(
                      fontWeight: FontWeight.w800,
                      color: BariBizColors.omborOrange,
                    ),
                  ),
                  onPressed: () => onChanged(stepQty(value, n, max: max)),
                ),
            ],
          ),
        ],
      ],
    );
  }
}
