import '../core/utils/formatters.dart';
import 'product_variant.dart';

export 'product_variant.dart';

/// Products whose latest delivery expires within [withinDays] days (or already expired), soonest first.
List<Product> expiringProducts(
  Iterable<Product> products, {
  int withinDays = 30,
  DateTime? now,
}) {
  final out = [
    for (final p in products)
      if (p.isActive && p.isExpiringSoon(withinDays: withinDays, now: now)) p,
  ];
  out.sort(
    (a, b) => (a.daysToExpiry(now) ?? 0).compareTo(b.daysToExpiry(now) ?? 0),
  );
  return out;
}

/// Products whose stock is counted (everything except cafe dishes): stocktake, intake pickers, low-stock lists.
List<Product> stockTrackedProducts(Iterable<Product> products) => [
  for (final p in products)
    if (p.trackStock) p,
];

class Product {
  const Product({
    required this.id,
    required this.name,
    required this.barcode,
    this.packBarcode,
    required this.category,
    required this.packQty,
    required this.stockQty,
    required this.minStockQty,
    required this.costPrice,
    required this.salePrice,
    this.packSalePrice,
    required this.isMarked,
    required this.isActive,
    required this.createdAt,
    required this.updatedAt,
    this.sku,
    this.isWeighed = false,
    String? unit,
    this.expiryDate,
    this.expiryDays,
    this.trackStock = true,
    this.minQty = 0,
    this.maxQty = 0,
    this.variants = const [],
  }) : _unit = unit;

  final String id;
  final String name;
  final String barcode;
  final String? packBarcode;
  final String category;
  final int packQty;
  final int stockQty;
  final int minStockQty;
  final int costPrice;
  final int salePrice;
  final int? packSalePrice;
  final bool isMarked;
  final bool isActive;
  final String createdAt;
  final String updatedAt;

  /// Optional internal article code (sent by the desktop); shown next to the barcode and searchable.
  final String? sku;

  /// Measured goods (kg, litr, metr): quantities are integer thousandths and prices are per whole unit.
  final bool isWeighed;

  final String? _unit;

  /// Reorder threshold in base units (0 = unset): at or below it the product goes on the order list.
  final int minQty;

  /// Target stock in base units (0 = unset) used to size the suggested order.
  final int maxQty;

  /// Sizes / colors (`variants` module). JSON `variants`, absent / null / [] = none. Inactive ones are kept.
  final List<ProductVariant> variants;

  /// Variants that can be sold / scanned.
  List<ProductVariant> get activeVariants => [
    for (final v in variants)
      if (v.isActive) v,
  ];

  /// The active variant whose barcode is [code] (trimmed), or null.
  ProductVariant? variantByBarcode(String code) {
    final c = code.trim();
    if (c.isEmpty) return null;
    for (final v in variants) {
      if (v.isActive && v.barcode == c) return v;
    }
    return null;
  }

  /// `dona`, `kg`, `litr` or `metr`. Absent (old server) means `dona`, or `kg` for a weighed product.
  String get unit => normalizeUnit(_unit, isWeighed: isWeighed);

  /// Latest delivery expiry as `YYYY-MM-DD` (null = none / old server).
  final String? expiryDate;

  /// Days until [expiryDate] as sent by the server (used when the date itself is missing).
  final int? expiryDays;

  /// Cafe mode: false = a dish (`taom`) sold without stock. JSON `track_stock`, absent = true (every shop product).
  final bool trackStock;

  /// A cafe dish: no stock, no intake, no stocktake, never low stock.
  bool get isDish => !trackStock;

  /// Days until the latest delivery expires (negative = expired), null when unknown.
  int? daysToExpiry([DateTime? now]) =>
      daysUntilDate(expiryDate, now ?? tashkentToday()) ?? expiryDays;

  /// Expires within [withinDays] days (or is already expired): the "Muddati yaqin" filter.
  bool isExpiringSoon({int withinDays = 30, DateTime? now}) {
    final d = daysToExpiry(now);
    return d != null && d <= withinDays;
  }

  /// `Muddati o'tgan`, `Muddati: 5 kun` or null when there is no expiry within 30 days.
  String? expiryLabel({DateTime? now}) {
    final d = daysToExpiry(now);
    if (d == null || d > 30) return null;
    if (d < 0) return "Muddati o'tgan";
    if (d == 0) return 'Muddati: bugun';
    return 'Muddati: $d kun';
  }

  /// A quantity of this product: `12,5 kg`, `3,2 litr`, `7,5 metr` or `38 dona`.
  String formatQty(int qty) =>
      isWeighed ? formatMeasured(qty, unit) : '$qty dona';

  /// Stock as shown in lists: `12,5 kg` for measured products, `6 blok + 2 dona` otherwise.
  String get stockLabel => isWeighed
      ? formatMeasuredStock(stockQty, unit)
      : formatStockPacks(stockQty, packQty);

  /// Stock with its exact base amount: `12,5 kg` or `6 blok + 2 dona (38 dona)`.
  String get stockDetailLabel =>
      isWeighed || stockQty <= 0 ? stockLabel : '$stockLabel ($stockQty dona)';

  /// Unit label of a price: `so'm/kg`, `so'm/litr`, `so'm/metr` or `so'm`.
  String get priceUnit => isWeighed ? "so'm/$unit" : "so'm";

  /// Value of [qty] base units at [price] (per kg for weighed products, per dona otherwise).
  int valueOf(int qty, int price) =>
      isWeighed ? weighedValueUzs(price, qty) : qty * price;

  /// Barcode, plus the SKU when there is one: `4780001 • SKU-12`.
  String get codeLine => sku == null ? barcode : '$barcode • $sku';

  /// Case-insensitive match on name, category, barcode, pack barcode or SKU. [query] is trimmed.
  bool matchesQuery(String query) {
    final q = query.trim().toLowerCase();
    if (q.isEmpty) return true;
    return name.toLowerCase().contains(q) ||
        category.toLowerCase().contains(q) ||
        barcode.toLowerCase().contains(q) ||
        (packBarcode?.toLowerCase().contains(q) ?? false) ||
        (sku?.toLowerCase().contains(q) ?? false) ||
        variants.any(
          (v) =>
              v.isActive &&
              ((v.barcode.isNotEmpty && v.barcode.toLowerCase().contains(q)) ||
                  (v.sku.isNotEmpty && v.sku.toLowerCase().contains(q))),
        );
  }

  static String? _cleanSku(Object? raw) {
    final v = raw?.toString().trim() ?? '';
    return v.isEmpty ? null : v;
  }

  static String? _cleanDate(Object? raw) {
    final v = raw?.toString().trim() ?? '';
    return v.length >= 10 ? v.substring(0, 10) : null;
  }

  // Dishes have no stock: never "tugagan", "kam qolgan" or minus.
  bool get isOutOfStock => trackStock && stockQty <= 0;

  /// Sold below zero (owner-approved oversell); shown in red as `Minus: -3 dona`.
  bool get isNegativeStock => trackStock && stockQty < 0;
  bool get isLowStock => trackStock && stockQty > 0 && stockQty <= minStockQty;
  int get effectivePackQty => packQty < 1 ? 1 : packQty;
  int get effectivePackCostPrice => costPrice * effectivePackQty;
  int get effectivePackSalePrice =>
      packSalePrice ?? (salePrice * effectivePackQty);

  Product copyWith({
    int? stockQty,
    int? costPrice,
    int? salePrice,
    bool? isActive,
    String? updatedAt,
    String? expiryDate,
    bool? trackStock,
    int? minQty,
    int? maxQty,
    List<ProductVariant>? variants,
  }) {
    return Product(
      id: id,
      name: name,
      barcode: barcode,
      packBarcode: packBarcode,
      category: category,
      packQty: packQty,
      stockQty: stockQty ?? this.stockQty,
      minStockQty: minStockQty,
      costPrice: costPrice ?? this.costPrice,
      salePrice: salePrice ?? this.salePrice,
      packSalePrice: packSalePrice,
      isMarked: isMarked,
      isActive: isActive ?? this.isActive,
      createdAt: createdAt,
      updatedAt: updatedAt ?? this.updatedAt,
      sku: sku,
      isWeighed: isWeighed,
      unit: _unit,
      expiryDate: expiryDate ?? this.expiryDate,
      expiryDays: expiryDate != null ? null : expiryDays,
      trackStock: trackStock ?? this.trackStock,
      minQty: minQty ?? this.minQty,
      maxQty: maxQty ?? this.maxQty,
      variants: variants ?? this.variants,
    );
  }

  factory Product.fromJson(Map<String, dynamic> json) {
    final rawUnit = normalizeUnit(
      json['unit'],
      isWeighed: json['is_weighed'] == true || json['is_weighed'] == 1,
    );
    // Measured units always keep is_weighed (old clients rely on it).
    final weighed =
        json['is_weighed'] == true ||
        json['is_weighed'] == 1 ||
        isMeasuredUnit(rawUnit);
    final unit = weighed ? rawUnit : 'dona';
    final id = (json['id'] ?? '').toString();
    return Product(
      id: id,
      name: (json['name'] ?? '').toString(),
      barcode: (json['barcode'] ?? '').toString(),
      packBarcode: json['pack_barcode']?.toString(),
      category: (json['category'] ?? 'Ichimliklar').toString(),
      packQty: (json['pack_qty'] as num?)?.toInt() ?? 1,
      stockQty: (json['stock_qty'] as num?)?.toInt() ?? 0,
      minStockQty: (json['min_stock_qty'] as num?)?.toInt() ?? 10,
      costPrice: (json['cost_price'] as num?)?.toInt() ?? 0,
      salePrice: (json['sale_price'] as num?)?.toInt() ?? 0,
      packSalePrice: (json['pack_sale_price'] as num?)?.toInt(),
      isMarked: json['is_marked'] == true,
      isActive: json['is_active'] != false,
      createdAt: (json['created_at'] ?? '').toString(),
      updatedAt: (json['updated_at'] ?? '').toString(),
      sku: _cleanSku(json['sku']),
      isWeighed: weighed,
      unit: unit,
      expiryDate: _cleanDate(json['expiry_date']),
      expiryDays: (json['expiry_days'] as num?)?.toInt(),
      trackStock: json['track_stock'] != false && json['track_stock'] != 0,
      minQty: (json['min_qty'] as num?)?.toInt() ?? 0,
      maxQty: (json['max_qty'] as num?)?.toInt() ?? 0,
      variants: ProductVariant.listFromJson(json['variants'], productId: id),
    );
  }

  Map<String, dynamic> toJson() {
    return {
      'id': id,
      'name': name,
      'barcode': barcode,
      'pack_barcode': packBarcode,
      'category': category,
      'pack_qty': packQty,
      'stock_qty': stockQty,
      'min_stock_qty': minStockQty,
      'cost_price': costPrice,
      'sale_price': salePrice,
      'pack_sale_price': packSalePrice,
      'is_marked': isMarked,
      'is_active': isActive,
      'created_at': createdAt,
      'updated_at': updatedAt,
      if (sku != null) 'sku': sku,
      if (isWeighed) 'is_weighed': isWeighed,
      'unit': unit,
      if (expiryDate != null) 'expiry_date': expiryDate,
      if (expiryDays != null) 'expiry_days': expiryDays,
      // Only dishes carry it, so a shop product serializes exactly as before (absent = true).
      if (!trackStock) 'track_stock': false,
      'min_qty': minQty,
      'max_qty': maxQty,
      // Only products with variants carry the key, so every other product serializes exactly as before.
      if (variants.isNotEmpty) 'variants': [for (final v in variants) v.toJson()],
    };
  }
}

/// A catalog hit of a scanned code: the product, whether its pack barcode matched, and the variant
/// whose barcode matched (null for the product's own barcodes).
class ProductCodeMatch {
  const ProductCodeMatch({
    required this.product,
    this.matchedPackBarcode = false,
    this.variant,
  });

  final Product product;
  final bool matchedPackBarcode;
  final ProductVariant? variant;
}

/// Looks [candidates] (most likely first) up in [products]: product / pack barcodes first, exactly as before;
/// only when none of them matches, an active variant barcode resolves to its parent product.
ProductCodeMatch? matchProductCode(
  Iterable<Product> products,
  Iterable<String> candidates,
) {
  for (final candidate in candidates) {
    for (final p in products) {
      final isUnit = p.barcode == candidate;
      if (isUnit || p.packBarcode == candidate) {
        return ProductCodeMatch(product: p, matchedPackBarcode: !isUnit);
      }
    }
  }
  for (final candidate in candidates) {
    for (final p in products) {
      final v = p.variantByBarcode(candidate);
      if (v != null) return ProductCodeMatch(product: p, variant: v);
    }
  }
  return null;
}
