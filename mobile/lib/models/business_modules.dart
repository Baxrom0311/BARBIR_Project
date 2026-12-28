/// Business type and modules of the paired shop (`GET /api/v1/shop/modules`, docs/design/business-types.md).
/// Same registry as the server (`backend/internal/models/modules.go`) and the kassa (`desktop/src/modules.rs`).
///
/// Unknown (never fetched, old server) or never configured = every module on, so the app behaves exactly as before.
class BusinessModules {
  const BusinessModules({
    this.businessType = 'grocery',
    this.configured = false,
    this.effective = const {},
  });

  /// Unknown: nothing hidden.
  static const unknown = BusinessModules();

  /// `grocery`, `cafe`, `fastfood`, `clothing` or `building`.
  final String businessType;

  /// False until the owner saved a module profile (then [effective] is authoritative).
  final bool configured;

  /// Codes of the modules that are on (`nasiya`, `reorder`, `price_tags`, `variants` ...).
  /// Clothing modules `variants`, `exchange`, `seasonal_discounts` are built; a never-configured shop's
  /// server list keeps them off, while [has] stays true here (read-only display only, e.g. product variants).
  final Set<String> effective;

  /// Modules built after the module profile existed (same list as the server's `opt_in`): OFF for a shop that never
  /// saved a profile, so grocery shops see nothing new.
  static const optIn = {'wholesale', 'delivery'};

  /// Every built module code (the server registry minus the "Tez orada" ones). Cafe-only: tables, kitchen,
  /// modifiers, recipes, waiter.
  static const built = {
    'pack_units', 'weighed', 'marking', 'nasiya', 'suppliers_debt', 'reorder', 'price_tags', 'expiry',
    'variants', 'exchange', 'seasonal_discounts',
    'wholesale', 'delivery', 'tables', 'kitchen', 'modifiers', 'recipes', 'waiter',
  };

  /// Whether a screen / button of module [code] is shown. Not configured = every module except the opt-in ones.
  bool has(String code) => configured ? effective.contains(code) : !optIn.contains(code);

  static const _types = {'grocery', 'cafe', 'fastfood', 'clothing', 'building'};

  /// Accepts the server reply (cloud or the kassa's Wi-Fi server); anything unreadable = [unknown].
  factory BusinessModules.fromJson(Map<String, dynamic> json) {
    final rawType = (json['business_type'] ?? '').toString().trim().toLowerCase();
    final type = rawType == 'shop' || rawType.isEmpty ? 'grocery' : rawType;
    final list = json['effective'];
    final configured = json['configured'] == true && list is List;
    return BusinessModules(
      businessType: _types.contains(type) ? type : 'grocery',
      configured: configured,
      effective: list is List ? list.map((e) => e.toString()).toSet() : const {},
    );
  }

  /// What [BusinessModules.fromJson] reads back (local cache).
  Map<String, dynamic> toJson() => {
    'business_type': businessType,
    'configured': configured,
    'effective': effective.toList()..sort(),
  };

  /// `Oziq-ovqat`, `Kafe`, `Fast-food`, `Kiyim` or `Qurilish`.
  String get businessTypeLabel {
    switch (businessType) {
      case 'cafe':
        return 'Kafe';
      case 'fastfood':
        return 'Fast-food';
      case 'clothing':
        return 'Kiyim';
      case 'building':
        return 'Qurilish';
      default:
        return 'Oziq-ovqat';
    }
  }
}
