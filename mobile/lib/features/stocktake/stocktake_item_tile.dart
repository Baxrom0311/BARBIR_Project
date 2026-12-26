import 'package:flutter/material.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../models/stocktake.dart';

/// One counted product: expected vs counted vs difference (dona and so'm at cost price).
class StocktakeItemTile extends StatelessWidget {
  const StocktakeItemTile({
    super.key,
    required this.item,
    required this.onEdit,
    required this.onRemove,
  });

  final StocktakeItem item;
  final VoidCallback onEdit;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final diff = item.diffQty;
    final color = diff == 0
        ? BariBizColors.kassaEmerald
        : (diff < 0 ? BariBizColors.danger : BariBizColors.info);
    final muted = TextStyle(
      fontSize: 12,
      color: Theme.of(context).colorScheme.onSurfaceVariant,
      fontFeatures: const [FontFeature.tabularFigures()],
    );
    String qty(int v) => item.isWeighed
        ? formatMeasuredStock(v, item.unit)
        : (v < 0
              ? formatStockPacks(v, item.packQty)
              : '${formatStockPacks(v, item.packQty)} ($v dona)');

    return Card(
      child: InkWell(
        borderRadius: BorderRadius.circular(16),
        onTap: onEdit,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 6, 4, 10),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      item.productName,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 14,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                  ),
                  IconButton(
                    tooltip: "Ro'yxatdan olib tashlash",
                    icon: const Icon(Icons.close_rounded),
                    onPressed: onRemove,
                  ),
                ],
              ),
              Text('Kutilgan: ${qty(item.expectedQty)}', style: muted),
              Text('Sanalgan: ${qty(item.countedQty)}', style: muted),
              const SizedBox(height: 4),
              Text(
                diff == 0
                    ? 'Farq yo\'q'
                    : 'Farq: ${item.isWeighed ? formatSignedMeasured(diff, item.unit) : '${diff > 0 ? '+' : ''}$diff dona'} • ${formatSignedUzs(item.diffValueUzs)}',
                style: TextStyle(
                  fontSize: 13,
                  fontWeight: FontWeight.w900,
                  color: color,
                  fontFeatures: const [FontFeature.tabularFigures()],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
