import 'package:flutter/material.dart';
import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../core/widgets/failed_events_banner.dart';
import '../../core/widgets/bari_components.dart';
import '../../models/product.dart';
import '../../models/warehouse_movement.dart';
import '../inventory/barcode_scanner_screen.dart';
import '../settings/qr_pairing_sheet.dart';
import '../stocktake/stocktake_screen.dart';
import 'delivery_session_screen.dart';
import 'product_form_sheet.dart';
import 'quick_price_sheet.dart';
import 'price_lists_screen.dart';
import 'reorder_screen.dart';
import 'quick_intake_sheet.dart';
import 'receipt/receipt_entry_screen.dart';
import 'writeoff_sheet.dart';

part 'warehouse_actions.dart';
part 'warehouse_movement_tile.dart';
part 'warehouse_sections.dart';

enum _StockFilter { all, low, out, expiring }

class WarehouseScreen extends StatefulWidget {
  const WarehouseScreen({
    super.key,
    required this.controller,
    this.onOpenSettings,
  });

  final AppController controller;
  final VoidCallback? onOpenSettings;

  @override
  State<WarehouseScreen> createState() => WarehouseScreenState();
}

class WarehouseScreenState extends State<WarehouseScreen> {
  _StockFilter _filter = _StockFilter.all;
  int _section = 0; // 0 = Tovarlar, 1 = Ombor harakatlari
  String _query = '';
  final _searchCtrl = TextEditingController();

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  /// Opens the product list on a stock filter: `all`, `low`, `out` or `expiring` (dashboard chips).
  void applyStockFilter(String name) {
    setState(() {
      _section = 0;
      _filter = switch (name) {
        'low' => _StockFilter.low,
        'out' => _StockFilter.out,
        'expiring' => _StockFilter.expiring,
        _ => _StockFilter.all,
      };
    });
  }


  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final allCount = c.products.length;
    final lowCount = c.products.where((p) => p.isLowStock).length;
    final outCount = c.products.where((p) => p.isOutOfStock).length;
    final expiringCount = c.products.where((p) => p.isExpiringSoon()).length;

    final filtered = c.products.where((p) {
      if (_filter == _StockFilter.low && !p.isLowStock) return false;
      if (_filter == _StockFilter.out && !p.isOutOfStock) return false;
      if (_filter == _StockFilter.expiring && !p.isExpiringSoon()) return false;
      return p.matchesQuery(_query);
    }).toList();

    final content = Column(
      children: [
        FailedEventsBanner(
          controller: c,
          onView: widget.onOpenSettings ?? () {},
        ),
        _buildValuationHeader(context, c),
        _buildSectionSwitcher(context, c, allCount),
        if (_section == 0)
          ..._buildProductsSection(
            context,
            c,
            filtered,
            allCount,
            lowCount,
            outCount,
            expiringCount,
          )
        else
          ..._buildMovementsSection(context, c),
      ],
    );

    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 54,
        title: const Text(
          'Ombor',
          style: TextStyle(fontSize: 20, fontWeight: FontWeight.w900),
        ),
        actions: [
          // Module "wholesale" (opt-in, e.g. building materials): price lists, read-only.
          if (c.hasModule('wholesale'))
            IconButton(
              tooltip: "Narx ro'yxatlari",
              icon: const Icon(Icons.price_change_outlined, size: 22),
              onPressed: () => Navigator.of(context).push<void>(
                MaterialPageRoute(
                  builder: (_) => PriceListsScreen(controller: c),
                ),
              ),
            ),
          // Module "reorder" off (Sozlamalar > Biznes turi va modullar): the button is hidden.
          if (c.hasModule('reorder'))
            IconButton(
              tooltip: "Buyurtma ro'yxati",
              icon: const Icon(Icons.shopping_cart_checkout, size: 22),
              onPressed: () => Navigator.of(context).push<void>(
                MaterialPageRoute(
                  builder: (_) => ReorderScreen(controller: c),
                ),
              ),
            ),
          IconButton(
            tooltip: 'Inventarizatsiya',
            icon: Badge(
              isLabelVisible: c.stocktake?.items.isNotEmpty ?? false,
              smallSize: 9,
              child: const Icon(Icons.fact_check_outlined, size: 22),
            ),
            onPressed: () => Navigator.of(context).push<void>(
              MaterialPageRoute(
                builder: (_) => StocktakeScreen(controller: c),
              ),
            ),
          ),
          const SizedBox(width: 4),
        ],
      ),
      body: content,
    );
  }
}
