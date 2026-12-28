/// One size / color of a product (`variants` module, docs/design/business-types.md).
/// Sent inside the product JSON by the server (`GET /api/v1/products`) and the kassa's Wi-Fi server.
library;

class ProductVariant {
  const ProductVariant({
    required this.id,
    required this.productId,
    this.size = '',
    this.color = '',
    this.sku = '',
    this.barcode = '',
    this.salePrice,
    this.stockQty = 0,
    this.isActive = true,
    this.updatedAt = '',
  });

  final String id;
  final String productId;

  /// `M`, `42` ... (may be empty).
  final String size;

  /// `Qora`, `Qizil` ... (may be empty).
  final String color;
  final String sku;
  final String barcode;

  /// Own price per unit; null = the product's `sale_price`.
  final int? salePrice;

  /// Stock in base units (dona).
  final int stockQty;

  /// Inactive variants are kept (history) but never matched by a scan or shown as sellable.
  final bool isActive;
  final String updatedAt;

  /// `M · Qora`, `42`, `Qizil` (empty parts skipped; empty when both are empty).
  String get label => [
    size.trim(),
    color.trim(),
  ].where((s) => s.isNotEmpty).join(' · ');

  /// `Futbolka · M · Qora` (just [productName] when the variant has no size / color).
  String fullName(String productName) {
    final l = label;
    return l.isEmpty ? productName : '$productName · $l';
  }

  /// The price a unit of this variant sells for: its own [salePrice], else [productSalePrice].
  int effectivePrice(int productSalePrice) {
    final own = salePrice;
    return own != null && own > 0 ? own : productSalePrice;
  }

  static int? _toInt(Object? raw) {
    if (raw == null) return null;
    if (raw is int) return raw;
    if (raw is num) return raw.round();
    final s = raw.toString().trim();
    if (s.isEmpty) return null;
    return int.tryParse(s) ?? double.tryParse(s)?.round();
  }

  static bool _toBool(Object? raw, {required bool fallback}) {
    if (raw == null) return fallback;
    if (raw is bool) return raw;
    if (raw is num) return raw != 0;
    final s = raw.toString().trim().toLowerCase();
    if (s == 'true' || s == '1') return true;
    if (s == 'false' || s == '0') return false;
    return fallback;
  }

  static String _str(Object? raw) => raw?.toString().trim() ?? '';

  /// Tolerant: numbers may arrive as int, double or string; missing fields get safe defaults.
  factory ProductVariant.fromJson(
    Map<String, dynamic> json, {
    String productId = '',
  }) {
    final pid = _str(json['product_id']);
    return ProductVariant(
      id: _str(json['id']),
      productId: pid.isEmpty ? productId : pid,
      size: _str(json['size']),
      color: _str(json['color']),
      sku: _str(json['sku']),
      barcode: _str(json['barcode']),
      salePrice: _toInt(json['sale_price']),
      stockQty: _toInt(json['stock_qty']) ?? 0,
      isActive: _toBool(json['is_active'], fallback: true),
      updatedAt: _str(json['updated_at']),
    );
  }

  /// Reads the `variants` value of a product JSON: absent / null / not a list = no variants.
  static List<ProductVariant> listFromJson(Object? raw, {String productId = ''}) {
    if (raw is! List) return const [];
    return [
      for (final e in raw)
        if (e is Map) ProductVariant.fromJson(Map<String, dynamic>.from(e), productId: productId),
    ];
  }

  /// What [ProductVariant.fromJson] reads back (local product cache).
  Map<String, dynamic> toJson() => {
    'id': id,
    'product_id': productId,
    'size': size,
    'color': color,
    'sku': sku,
    'barcode': barcode,
    'sale_price': salePrice,
    'stock_qty': stockQty,
    'is_active': isActive,
    'updated_at': updatedAt,
  };
}
