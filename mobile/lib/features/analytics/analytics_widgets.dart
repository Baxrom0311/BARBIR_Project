import 'package:flutter/material.dart';

import '../../core/services/analytics_api.dart';
import 'analytics_format.dart';

/// Small shared pieces for the analytics screens.

BoxDecoration cardDecoration(BuildContext context) {
  final cs = Theme.of(context).colorScheme;
  return BoxDecoration(
    color: Theme.of(context).cardColor,
    borderRadius: BorderRadius.circular(16),
    border: Border.all(color: cs.outlineVariant.withValues(alpha: 0.6)),
  );
}

class StatusBadge extends StatelessWidget {
  const StatusBadge(this.status, {super.key});
  final String status;

  @override
  Widget build(BuildContext context) {
    final c = statusColor(status);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 3),
      decoration: BoxDecoration(
        color: c.withValues(alpha: 0.14),
        borderRadius: BorderRadius.circular(20),
      ),
      child: Text(
        statusLabel(status),
        style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w800, color: c),
      ),
    );
  }
}

class MiniChip extends StatelessWidget {
  const MiniChip(this.text, {super.key, this.color});
  final String text;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final c = color ?? Theme.of(context).colorScheme.onSurfaceVariant;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
      decoration: BoxDecoration(
        border: Border.all(color: c.withValues(alpha: 0.5)),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        text,
        style: TextStyle(fontSize: 11, fontWeight: FontWeight.w700, color: c),
      ),
    );
  }
}

class StatTile extends StatelessWidget {
  const StatTile(this.label, this.value, {super.key, this.hint});
  final String label;
  final String value;
  final String? hint;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: cardDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(label, style: TextStyle(fontSize: 11.5, color: muted)),
          const SizedBox(height: 3),
          Text(
            value,
            style: const TextStyle(
              fontSize: 15,
              fontWeight: FontWeight.w800,
              fontFeatures: [FontFeature.tabularFigures()],
            ),
          ),
          if (hint != null)
            Text(hint!, style: TextStyle(fontSize: 10.5, color: muted)),
        ],
      ),
    );
  }
}

/// A single insight card (also used inside the product sheet).
class InsightCard extends StatelessWidget {
  const InsightCard(this.insight, {super.key, this.onTap});
  final AnalyticsInsight insight;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = severityColor(insight.severity);
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return Material(
      color: Colors.transparent,
      child: InkWell(
        borderRadius: BorderRadius.circular(16),
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.all(12),
          decoration: cardDecoration(context),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                padding: const EdgeInsets.all(8),
                decoration: BoxDecoration(
                  color: c.withValues(alpha: 0.14),
                  borderRadius: BorderRadius.circular(10),
                ),
                child: Icon(insightIcon(insight.type), size: 20, color: c),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      insight.title,
                      style: const TextStyle(
                        fontSize: 13.5,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                    if (insight.action.isNotEmpty) ...[
                      const SizedBox(height: 3),
                      Text(
                        insight.action,
                        style: TextStyle(fontSize: 12.5, color: muted),
                      ),
                    ],
                    const SizedBox(height: 6),
                    Wrap(
                      spacing: 6,
                      runSpacing: 4,
                      children: [
                        MiniChip(insightTypeLabel(insight.type), color: c),
                        if (confidenceLabel(insight.confidence).isNotEmpty)
                          MiniChip(confidenceLabel(insight.confidence)),
                      ],
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Seven bars (Sunday first), mean = 1.0.
class WeekdayBars extends StatelessWidget {
  const WeekdayBars(this.index, {super.key});
  final List<double> index;

  @override
  Widget build(BuildContext context) {
    if (index.length != 7) return const SizedBox.shrink();
    final maxV = index.reduce((a, b) => a > b ? a : b);
    final accent = Theme.of(context).colorScheme.primary;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return SizedBox(
      height: 92,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.end,
        children: [
          for (var i = 0; i < 7; i++)
            Expanded(
              child: Column(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  Text(
                    index[i].toStringAsFixed(1),
                    style: TextStyle(fontSize: 10, color: muted),
                  ),
                  const SizedBox(height: 2),
                  Container(
                    height: maxV <= 0 ? 2 : 50 * (index[i] / maxV) + 2,
                    margin: const EdgeInsets.symmetric(horizontal: 5),
                    decoration: BoxDecoration(
                      color: index[i] >= 1.0
                          ? accent
                          : accent.withValues(alpha: 0.35),
                      borderRadius: BorderRadius.circular(4),
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    kWeekdaysSunFirst[i],
                    style: TextStyle(fontSize: 10.5, color: muted),
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}
