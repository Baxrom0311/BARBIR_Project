import 'package:flutter/material.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../models/stocktake.dart';

Future<bool> confirmStocktakeAction(
  BuildContext context, {
  required String title,
  required Widget content,
  required String confirmLabel,
  Color color = BariBizColors.danger,
}) async {
  final ok = await showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Text(title, style: const TextStyle(fontWeight: FontWeight.w900)),
      content: SingleChildScrollView(child: content),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(ctx).pop(false),
          child: const Text('Orqaga'),
        ),
        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: color,
            foregroundColor: Colors.white,
            minimumSize: const Size(64, 48),
          ),
          onPressed: () => Navigator.of(ctx).pop(true),
          child: Text(confirmLabel),
        ),
      ],
    ),
  );
  return ok == true;
}

Future<bool> confirmFinishStocktake(
  BuildContext context,
  StocktakeDraft draft, {
  required int totalProducts,
}) {
  return confirmStocktakeAction(
    context,
    title: 'Inventarizatsiyani yakunlash',
    confirmLabel: 'Yakunlash',
    color: BariBizColors.omborOrange,
    content: Text(
      'Sanaldi: ${draft.items.length} / $totalProducts ta tovar\n'
      'Tafovutli: ${draft.discrepancyCount} ta\n'
      'Kamomad: ${formatSignedUzs(draft.shortageValueUzs)}\n'
      'Ortiqcha: ${formatSignedUzs(draft.surplusValueUzs)}\n'
      'Jami farq: ${formatSignedUzs(draft.totalDiffValueUzs)}\n\n'
      "Faqat sanalgan tovarlar qoldig'i tuzatiladi, qolganlari o'zgarmaydi.",
    ),
  );
}
