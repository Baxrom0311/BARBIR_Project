import 'package:flutter/material.dart';

import '../state/app_controller.dart';
import '../theme/app_theme.dart';

/// Red banner shown while the server has rejected queued events: they never arrive on their own, so
/// the owner must see them without opening Sozlamalar. Renders nothing when there are none.
class FailedEventsBanner extends StatelessWidget {
  const FailedEventsBanner({
    super.key,
    required this.controller,
    required this.onView,
  });

  final AppController controller;
  final VoidCallback onView;

  @override
  Widget build(BuildContext context) {
    final n = controller.failedEvents.length;
    if (n == 0) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.fromLTRB(14, 8, 14, 0),
      child: Material(
        color: BariBizColors.danger.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(12),
        child: InkWell(
          key: const Key('failed-events-banner'),
          borderRadius: BorderRadius.circular(12),
          onTap: onView,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(12),
              border: Border.all(
                color: BariBizColors.danger.withValues(alpha: 0.5),
              ),
            ),
            child: Row(
              children: [
                const Icon(
                  Icons.error_outline_rounded,
                  size: 20,
                  color: BariBizColors.danger,
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    "Server $n ta amalni rad etdi. Ko'rish",
                    style: const TextStyle(
                      fontSize: 12.5,
                      fontWeight: FontWeight.w800,
                      color: BariBizColors.danger,
                    ),
                  ),
                ),
                const Icon(
                  Icons.chevron_right_rounded,
                  color: BariBizColors.danger,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
