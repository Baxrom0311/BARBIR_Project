/// Offline stocktake (`Inventarizatsiya`) draft. All quantities are integers in base units (dona).
library;

import '../core/utils/formatters.dart';

/// Pack math: `total = packs * packQty + units`.
int stocktakeTotalUnits({
  required int packs,
  required int units,
  required int packQty,
}) => packs * (packQty < 1 ? 1 : packQty) + units;

class StocktakeItem {
  const StocktakeItem({
    required this.productId,
    required this.productName,
    required this.barcode,
    required this.packQty,
    required this.expectedQty,
    required this.countedQty,
    required this.unitCost,
    this.markingKeys = const [],
    this.isWeighed = false,
    this.unit = 'kg',
  });

  final String productId;
  final String productName;
  final String barcode;
  final int packQty;

  /// Cached stock at the moment the product was first counted.
  final int expectedQty;
  final int countedQty;
  final int unitCost;

  /// DataMatrix identities already counted for this product.
  final List<String> markingKeys;

  /// Weighed product: expected/counted/diff are grams and [unitCost] is so'm per kg.
  final bool isWeighed;

  /// Unit of a measured item (`kg`, `litr`, `metr`); ignored when [isWeighed] is false.
  final String unit;

  int get diffQty => countedQty - expectedQty;
  int get diffValueUzs =>
      isWeighed ? weighedValueUzs(unitCost, diffQty) : diffQty * unitCost;

  StocktakeItem copyWith({int? countedQty, List<String>? markingKeys}) =>
      StocktakeItem(
        productId: productId,
        productName: productName,
        barcode: barcode,
        packQty: packQty,
        expectedQty: expectedQty,
        countedQty: countedQty ?? this.countedQty,
        unitCost: unitCost,
        markingKeys: markingKeys ?? this.markingKeys,
        isWeighed: isWeighed,
        unit: unit,
      );

  /// Exactly the fields of Go `models.InventoryAuditItem`.
  Map<String, dynamic> toAuditJson() => {
    'product_id': productId,
    'product_name': productName,
    'barcode': barcode,
    'pack_qty': packQty,
    'expected_qty': expectedQty,
    'counted_qty': countedQty,
    'diff_qty': diffQty,
    'unit_cost': unitCost,
    'diff_value_uzs': diffValueUzs,
  };

  Map<String, dynamic> toJson() => {
    ...toAuditJson(),
    'marking_keys': markingKeys,
    if (isWeighed) 'is_weighed': true,
    if (isWeighed && unit != 'kg') 'unit': unit,
  };

  factory StocktakeItem.fromJson(Map<String, dynamic> j) => StocktakeItem(
    productId: (j['product_id'] ?? '').toString(),
    productName: (j['product_name'] ?? '').toString(),
    barcode: (j['barcode'] ?? '').toString(),
    packQty: (j['pack_qty'] as num?)?.toInt() ?? 1,
    expectedQty: (j['expected_qty'] as num?)?.toInt() ?? 0,
    countedQty: (j['counted_qty'] as num?)?.toInt() ?? 0,
    unitCost: (j['unit_cost'] as num?)?.toInt() ?? 0,
    markingKeys: [
      for (final k in (j['marking_keys'] as List? ?? const [])) k.toString(),
    ],
    isWeighed: j['is_weighed'] == true,
    unit: normalizeUnit(j['unit'], isWeighed: true),
  );
}

class StocktakeDraft {
  const StocktakeDraft({
    required this.id,
    required this.startedAt,
    this.items = const [],
  });

  /// Also the audit id, so a re-submitted draft is de-duplicated by the servers.
  final String id;
  final String startedAt;
  final List<StocktakeItem> items;

  StocktakeItem? itemFor(String productId) {
    for (final i in items) {
      if (i.productId == productId) return i;
    }
    return null;
  }

  bool hasMarking(String key) => items.any((i) => i.markingKeys.contains(key));

  int get discrepancyCount => items.where((i) => i.diffQty != 0).length;
  int get totalDiffValueUzs => items.fold(0, (s, i) => s + i.diffValueUzs);
  int get shortageValueUzs =>
      items.fold(0, (s, i) => i.diffValueUzs < 0 ? s + i.diffValueUzs : s);
  int get surplusValueUzs =>
      items.fold(0, (s, i) => i.diffValueUzs > 0 ? s + i.diffValueUzs : s);

  /// Replaces the item of the same product, or puts a new one on top of the list.
  StocktakeDraft withItem(StocktakeItem item) {
    final exists = itemFor(item.productId) != null;
    return StocktakeDraft(
      id: id,
      startedAt: startedAt,
      items: exists
          ? [for (final i in items) i.productId == item.productId ? item : i]
          : [item, ...items],
    );
  }

  StocktakeDraft without(String productId) => StocktakeDraft(
    id: id,
    startedAt: startedAt,
    items: items.where((i) => i.productId != productId).toList(),
  );

  /// Exactly the fields of Go `models.InventoryAuditRecord`. Only counted products are listed.
  Map<String, dynamic> toAuditPayload({
    required String title,
    required String auditorName,
    required int totalProducts,
    required String createdAt,
    String notes = '',
  }) => {
    'id': id,
    'title': title,
    'auditor_name': auditorName,
    'total_products': totalProducts,
    'counted_products': items.length,
    'discrepancy_count': discrepancyCount,
    'total_diff_value_uzs': totalDiffValueUzs,
    'notes': notes,
    'created_at': createdAt,
    'items': [for (final i in items) i.toAuditJson()],
  };

  Map<String, dynamic> toJson() => {
    'id': id,
    'started_at': startedAt,
    'items': [for (final i in items) i.toJson()],
  };

  factory StocktakeDraft.fromJson(Map<String, dynamic> j) => StocktakeDraft(
    id: (j['id'] ?? '').toString(),
    startedAt: (j['started_at'] ?? '').toString(),
    items: [
      for (final i in (j['items'] as List? ?? const []))
        StocktakeItem.fromJson(i as Map<String, dynamic>),
    ],
  );
}
