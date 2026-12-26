import '../core/utils/formatters.dart';

/// Unified Warehouse Movement entry (`Yangi tovar`, `Kirim`, `Spisaniye`, `Inventar`)
/// shared between Mobile offline ledger and Go Backend (`GET /api/v1/movements`).
class WarehouseMovement {
  const WarehouseMovement({
    required this.id,
    required this.kind,
    required this.productId,
    required this.productName,
    required this.barcode,
    required this.qtyDelta,
    required this.totalUzs,
    required this.note,
    required this.actor,
    required this.createdAt,
    required this.synced,
    this.isWeighed = false,
    this.unit = 'kg',
  });

  final String id;
  final String kind; // 'yangi_tovar' | 'kirim' | 'spisaniye' | 'inventar'
  final String productId;
  final String productName;
  final String barcode;
  final int qtyDelta;
  final int totalUzs;
  final String note;
  final String actor;
  final String createdAt;
  final bool synced;

  /// `qtyDelta` is grams (weighed product) and is shown in kg.
  final bool isWeighed;

  /// Unit of a measured movement (`kg`, `litr`, `metr`); ignored when [isWeighed] is false.
  final String unit;

  WarehouseMovement copyWith({bool? synced, bool? isWeighed, String? unit}) => WarehouseMovement(
    id: id,
    kind: kind,
    productId: productId,
    productName: productName,
    barcode: barcode,
    qtyDelta: qtyDelta,
    totalUzs: totalUzs,
    note: note,
    actor: actor,
    createdAt: createdAt,
    synced: synced ?? this.synced,
    isWeighed: isWeighed ?? this.isWeighed,
    unit: unit ?? this.unit,
  );

  factory WarehouseMovement.fromJson(
    Map<String, dynamic> j, {
    bool defaultSynced = true,
  }) => WarehouseMovement(
    id: (j['id'] ?? '').toString(),
    kind: (j['kind'] ?? 'kirim').toString(),
    productId: (j['product_id'] ?? '').toString(),
    productName: (j['product_name'] ?? '').toString(),
    barcode: (j['barcode'] ?? '').toString(),
    qtyDelta: (j['qty_delta'] as num?)?.toInt() ?? 0,
    totalUzs: (j['total_uzs'] as num?)?.toInt() ?? 0,
    note: (j['note'] ?? '').toString(),
    actor: (j['actor'] ?? '').toString(),
    createdAt: (j['created_at'] ?? '').toString(),
    synced: j['synced'] == null ? defaultSynced : (j['synced'] == true),
    isWeighed: j['is_weighed'] == true || isMeasuredUnit(j['unit']?.toString()),
    unit: normalizeUnit(j['unit'], isWeighed: true),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'kind': kind,
    'product_id': productId,
    'product_name': productName,
    'barcode': barcode,
    'qty_delta': qtyDelta,
    'total_uzs': totalUzs,
    'note': note,
    'actor': actor,
    'created_at': createdAt,
    'synced': synced,
    if (isWeighed) 'is_weighed': true,
    if (isWeighed && unit != 'kg') 'unit': unit,
  };
}
