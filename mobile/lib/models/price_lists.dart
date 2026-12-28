/// Wholesale price lists of the shop (module `wholesale`, docs/design/business-types.md), read-only on the phone.
/// Server: `GET /api/v1/price-lists` and `GET /api/v1/price-lists/{id}/prices` (backend/internal/models/pricelist.go);
/// the kassa owns the data. "Chakana" (retail) is each product's sale price and is not a list.
///
/// Parsed tolerantly: a missing field is empty / 0, rows without an id are dropped.
library;

int _i(Object? v) => v is num ? v.round() : 0;
String _s(Object? v) => v is String ? v.trim() : '';

/// Reserved id of the retail list (its rows carry quantity tiers only).
const String kRetailPriceListId = 'chakana';

class PriceList {
  const PriceList({required this.id, required this.name, this.sortOrder = 0, this.products = 0});

  final String id;
  final String name;
  final int sortOrder;

  /// Products with an own price or quantity tiers in this list.
  final int products;

  static PriceList? tryParse(Object? raw) {
    if (raw is! Map) return null;
    final j = raw.cast<String, dynamic>();
    final id = _s(j['id']);
    if (id.isEmpty) return null;
    return PriceList(id: id, name: _s(j['name']), sortOrder: _i(j['sort_order']), products: _i(j['products']));
  }
}

class PriceListCustomer {
  const PriceListCustomer({required this.id, required this.name, this.phone = '', this.priceListId = ''});

  final String id;
  final String name;
  final String phone;

  /// "" = Chakana.
  final String priceListId;

  static PriceListCustomer? tryParse(Object? raw) {
    if (raw is! Map) return null;
    final j = raw.cast<String, dynamic>();
    final id = _s(j['customer_id']);
    if (id.isEmpty) return null;
    final list = _s(j['price_list_id']);
    return PriceListCustomer(
      id: id,
      name: _s(j['customer_name']),
      phone: _s(j['phone']),
      priceListId: list == kRetailPriceListId ? '' : list,
    );
  }
}

/// The `GET /api/v1/price-lists` answer.
class PriceLists {
  const PriceLists({this.lists = const [], this.customers = const []});

  final List<PriceList> lists;
  final List<PriceListCustomer> customers;

  factory PriceLists.fromJson(Map<String, dynamic> json) {
    final rawLists = json['lists'];
    final rawCustomers = json['customers'];
    final lists = <PriceList>[
      if (rawLists is List)
        for (final e in rawLists)
          if (PriceList.tryParse(e) case final l?) l,
    ]..sort((a, b) => a.sortOrder != b.sortOrder ? a.sortOrder.compareTo(b.sortOrder) : a.name.compareTo(b.name));
    return PriceLists(
      lists: List.unmodifiable(lists),
      customers: List.unmodifiable([
        if (rawCustomers is List)
          for (final e in rawCustomers)
            if (PriceListCustomer.tryParse(e) case final c?) c,
      ]),
    );
  }

  /// Name of list [id] ("" or unknown = "Chakana").
  String nameOf(String id) {
    for (final l in lists) {
      if (l.id == id) return l.name;
    }
    return 'Chakana';
  }

  /// Customers assigned to list [id].
  List<PriceListCustomer> customersOf(String id) => customers.where((c) => c.priceListId == id).toList();
}

/// From [minQty] base units (dona, or thousandths of kg / litr / metr) the price per base unit is [price].
class PriceTier {
  const PriceTier({required this.minQty, required this.price});

  final int minQty;
  final int price;
}

/// One product of `GET /api/v1/price-lists/{id}/prices`.
class ProductPrice {
  const ProductPrice({
    required this.productId,
    required this.productName,
    this.barcode = '',
    this.unit = 'dona',
    this.salePrice = 0,
    this.price,
    this.tiers = const [],
  });

  final String productId;
  final String productName;
  final String barcode;

  /// `dona`, `kg`, `litr` or `metr`.
  final String unit;
  final int salePrice;

  /// Null = the product's sale price.
  final int? price;

  /// Ascending by [PriceTier.minQty].
  final List<PriceTier> tiers;

  bool get measured => unit == 'kg' || unit == 'litr' || unit == 'metr';

  /// The list price per unit: own price, else the sale price.
  int get listPrice => price ?? salePrice;

  /// "50" (dona) / "2.5" (metr) for a tier's base quantity.
  String qtyText(int base) {
    if (!measured) return '$base';
    final whole = base ~/ 1000;
    final frac = (base % 1000).toString().padLeft(3, '0').replaceAll(RegExp(r'0+$'), '');
    return frac.isEmpty ? '$whole' : '$whole.$frac';
  }

  /// Price per unit of [qty] base units: best tier reached, else [listPrice] (same rule as the kassa).
  int unitPriceFor(int qty) {
    var p = listPrice;
    for (final t in tiers) {
      if (qty >= t.minQty) p = t.price;
    }
    return p;
  }

  static ProductPrice? tryParse(Object? raw) {
    if (raw is! Map) return null;
    final j = raw.cast<String, dynamic>();
    final id = _s(j['product_id']);
    if (id.isEmpty) return null;
    final rawTiers = j['tiers'];
    final tiers = <PriceTier>[
      if (rawTiers is List)
        for (final t in rawTiers)
          if (t is Map && _i(t['min_qty']) > 0) PriceTier(minQty: _i(t['min_qty']), price: _i(t['price'])),
    ]..sort((a, b) => a.minQty.compareTo(b.minQty));
    final unit = _s(j['unit']);
    return ProductPrice(
      productId: id,
      productName: _s(j['product_name']),
      barcode: _s(j['barcode']),
      unit: unit.isEmpty ? 'dona' : unit,
      salePrice: _i(j['sale_price']),
      price: j['price'] is num ? _i(j['price']) : null,
      tiers: List.unmodifiable(tiers),
    );
  }

  static List<ProductPrice> listFromJson(Map<String, dynamic> json) {
    final raw = json['prices'];
    return List.unmodifiable([
      if (raw is List)
        for (final e in raw)
          if (ProductPrice.tryParse(e) case final p?) p,
    ]);
  }
}
