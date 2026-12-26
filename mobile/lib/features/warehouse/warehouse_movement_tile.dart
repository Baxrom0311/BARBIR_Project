// ignore_for_file: invalid_use_of_protected_member
part of 'warehouse_screen.dart';

class _MovementTile extends StatelessWidget {
  const _MovementTile({required this.movement});

  final WarehouseMovement movement;

  @override
  Widget build(BuildContext context) {
    final (
      Color badgeColor,
      IconData icon,
      String kindLabel,
    ) = switch (movement.kind) {
      'yangi_tovar' => (
        BariBizColors.kassaEmerald,
        Icons.add_box_rounded,
        'Yangi tovar',
      ),
      'spisaniye' => (
        BariBizColors.danger,
        Icons.remove_circle_outline_rounded,
        'Spisaniye',
      ),
      'ochirildi' => (
        BariBizColors.danger,
        Icons.delete_outline_rounded,
        "O'chirildi",
      ),
      'inventar' => (
        const Color(0xFF3B82F6),
        Icons.fact_check_rounded,
        'Inventar',
      ),
      _ => (BariBizColors.omborOrange, Icons.south_west_rounded, 'Kirim'),
    };

    final qtyStr = movement.kind == 'inventar'
        ? '${movement.qtyDelta} ta tovar'
        : movement.isWeighed
        ? formatSignedMeasured(movement.qtyDelta, movement.unit)
        : (movement.qtyDelta >= 0
              ? '+${movement.qtyDelta} dona'
              : '${movement.qtyDelta} dona');

    return Card(
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(14),
        side: BorderSide(color: Theme.of(context).dividerColor),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 13, vertical: 11),
        child: Row(
          children: [
            Container(
              width: 38,
              height: 38,
              decoration: BoxDecoration(
                color: badgeColor.withValues(alpha: 0.13),
                borderRadius: BorderRadius.circular(11),
              ),
              child: Icon(icon, color: badgeColor, size: 20),
            ),
            const SizedBox(width: 11),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          movement.productName,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            fontSize: 13.5,
                            fontWeight: FontWeight.w800,
                          ),
                        ),
                      ),
                      const SizedBox(width: 6),
                      Text(
                        qtyStr,
                        style: TextStyle(
                          fontSize: 12.5,
                          fontWeight: FontWeight.w900,
                          color: badgeColor,
                          fontFeatures: const [FontFeature.tabularFigures()],
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 3),
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          '$kindLabel${movement.note.isNotEmpty ? " • ${movement.note}" : ""}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 11.5,
                            color: Theme.of(context)
                                .colorScheme
                                .onSurfaceVariant,
                          ),
                        ),
                      ),
                      const SizedBox(width: 6),
                      if (movement.totalUzs != 0)
                        Text(
                          "${formatUzs(movement.totalUzs.abs())} so'm",
                          style: const TextStyle(
                            fontSize: 11.5,
                            fontWeight: FontWeight.w700,
                            fontFeatures: [FontFeature.tabularFigures()],
                          ),
                        ),
                    ],
                  ),
                  const SizedBox(height: 3),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      Text(
                        '${movement.actor} • ${formatTashkentDateTime(movement.createdAt)}',
                        style: TextStyle(
                          fontSize: 10.5,
                          color: Theme.of(context).colorScheme.onSurfaceVariant,
                        ),
                      ),
                      Text(
                        movement.synced ? 'POS ✓' : 'Navbatda',
                        style: TextStyle(
                          fontSize: 10.5,
                          fontWeight: FontWeight.w800,
                          color: movement.synced
                              ? BariBizColors.kassaEmerald
                              : BariBizColors.omborOrange,
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
