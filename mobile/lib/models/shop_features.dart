/// The shop's feature profile (desktop `CafeFeatures` JSON) from `GET /api/v1/shop/features`.
/// Absent / empty / unknown `business_type` = a plain shop, and the app behaves exactly as before.
class ShopFeatures {
  const ShopFeatures({this.businessType = 'shop', this.raw = const {}});

  static const shop = ShopFeatures();

  /// `shop`, `fastfood` or `cafe`.
  final String businessType;

  /// The whole feature object as received (module switches are kept for later use).
  final Map<String, dynamic> raw;

  /// Fast-food or cafe: dishes (`track_stock = false`) and the "Qoldiqsiz (taom)" switch exist.
  bool get isCafe => businessType == 'fastfood' || businessType == 'cafe';

  /// Desktop `CafeFeatures.waiter_app` ("Ofitsiant telefoni"); absent = off.
  bool get waiterApp => _flag(raw['waiter_app']);

  /// Desktop `CafeFeatures.tables`; absent = off.
  bool get tables => _flag(raw['tables']);

  /// The "Ofitsiant" tab is shown only for a cafe with both the waiter app and tables switched on.
  bool get showsWaiter => isCafe && waiterApp && tables;

  static bool _flag(Object? v) =>
      v == true || (v is num && v != 0) || (v is String && v.trim().toLowerCase() == 'true');

  /// `Do'kon`, `Fast-food` or `Kafe`.
  String get businessTypeLabel {
    switch (businessType) {
      case 'fastfood':
        return 'Fast-food';
      case 'cafe':
        return 'Kafe';
      default:
        return "Do'kon";
    }
  }

  static String _normalizeType(Object? raw) {
    final v = (raw ?? '').toString().trim().toLowerCase();
    return (v == 'fastfood' || v == 'cafe') ? v : 'shop';
  }

  /// Accepts the server reply `{"features": {...}, "updated_at": "..."}` or the feature object itself.
  factory ShopFeatures.fromJson(Map<String, dynamic> json) {
    final inner = json['features'];
    final Map<String, dynamic> obj = inner is Map
        ? Map<String, dynamic>.from(inner)
        : (json.containsKey('business_type') ? json : const {});
    return ShopFeatures(
      businessType: _normalizeType(obj['business_type']),
      raw: obj,
    );
  }

  /// The feature object (what [ShopFeatures.fromJson] reads back), used for the local cache.
  Map<String, dynamic> toJson() => {...raw, 'business_type': businessType};
}
