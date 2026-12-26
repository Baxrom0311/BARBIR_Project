import 'package:flutter/material.dart';
import '../theme/app_theme.dart';

/// Reusable crisp pill badge with subtle neutral or brand styling.
class BariPill extends StatelessWidget {
  const BariPill({
    super.key,
    required this.text,
    this.color = BariBizColors.lightTextMuted,
    this.backgroundColor,
    this.fontSize = 11,
    this.icon,
  });

  final String text;
  final Color color;
  final Color? backgroundColor;
  final double fontSize;
  final IconData? icon;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
      decoration: BoxDecoration(
        color: backgroundColor ?? color.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (icon != null) ...[
            Icon(icon, size: fontSize + 2, color: color),
            const SizedBox(width: 4),
          ],
          Flexible(
            child: Text(
              text,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: fontSize,
                fontWeight: FontWeight.w700,
                color: color,
                fontFeatures: const [FontFeature.tabularFigures()],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Crisp custom Filter Pill (zero ugly brown Material 3 ChoiceChip outlines).
class BariFilterPill extends StatelessWidget {
  const BariFilterPill({
    super.key,
    required this.label,
    required this.selected,
    required this.onTap,
    this.activeColor = BariBizColors.obsidian,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;
  final Color activeColor;

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = selected
        ? activeColor
        : (isDark ? BariBizColors.darkCard : Colors.white);
    final border = selected
        ? activeColor
        : (isDark ? BariBizColors.darkBorder : BariBizColors.lightBorder);
    final fg = selected
        ? Colors.white
        : (isDark
            ? BariBizColors.darkTextPrimary
            : BariBizColors.lightTextPrimary);

    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(20),
      child: InkWell(
        borderRadius: BorderRadius.circular(20),
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(20),
            border: Border.all(color: border),
          ),
          child: Text(
            label,
            style: TextStyle(
              fontSize: 12.5,
              fontWeight: FontWeight.w700,
              color: fg,
            ),
          ),
        ),
      ),
    );
  }
}

/// Sleek Obsidian Header Banner for top KPIs (eliminates cluttered white boxes).
class ObsidianHeroCard extends StatelessWidget {
  const ObsidianHeroCard({
    super.key,
    required this.child,
    this.accentBorder,
  });

  final Widget child;
  final Color? accentBorder;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(
        color: BariBizColors.obsidian,
        borderRadius: BorderRadius.circular(20),
        border: Border.all(
          color: accentBorder ?? BariBizColors.obsidianBorder,
          width: accentBorder != null ? 1.5 : 1,
        ),
        boxShadow: [
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.14),
            blurRadius: 16,
            offset: const Offset(0, 6),
          ),
        ],
      ),
      child: child,
    );
  }
}

/// Bari Biz! compact brand wordmark for app bars.
class BariBizBrandBadge extends StatelessWidget {
  const BariBizBrandBadge({
    super.key,
    required this.roleLabel,
    required this.accent,
  });

  final String roleLabel;
  final Color accent;

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          width: 32,
          height: 32,
          decoration: BoxDecoration(
            color: BariBizColors.obsidian,
            borderRadius: BorderRadius.circular(9),
            border: Border.all(color: accent.withValues(alpha: 0.5)),
          ),
          child: Icon(Icons.auto_awesome, color: accent, size: 18),
        ),
        const SizedBox(width: 10),
        Flexible(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    'BARI BIZ',
                    style: TextStyle(
                      fontSize: 15,
                      fontWeight: FontWeight.w900,
                      letterSpacing: 0.3,
                      color: Theme.of(context).colorScheme.onSurface,
                    ),
                  ),
                  Text(
                    '!',
                    style: TextStyle(
                      fontSize: 16,
                      fontWeight: FontWeight.w900,
                      color: accent,
                    ),
                  ),
                ],
              ),
              Text(
                roleLabel,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 11,
                  fontWeight: FontWeight.w600,
                  color: Theme.of(context).colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}
