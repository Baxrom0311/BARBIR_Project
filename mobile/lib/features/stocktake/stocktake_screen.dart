import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../models/product.dart';
import '../../models/stocktake.dart';
import '../inventory/barcode_scanner_screen.dart';
import 'stocktake_count_sheet.dart';
import 'stocktake_dialogs.dart';
import 'stocktake_item_tile.dart';

/// `Ombor Inventarizatsiyasi`: scan or search, enter Blok + Dona, review differences, finish.
class StocktakeScreen extends StatefulWidget {
  const StocktakeScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<StocktakeScreen> createState() => _StocktakeScreenState();
}

class _StocktakeScreenState extends State<StocktakeScreen> {
  final _search = TextEditingController();
  bool _busy = false;

  AppController get _c => widget.controller;

  @override
  void initState() {
    super.initState();
    // The draft only lives on the phone (nothing is booked until YAKUNLASH), so there is no start screen.
    if (_c.stocktake == null) unawaited(_c.startStocktake());
  }

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  void _toast(String text, Color color) {
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text), backgroundColor: color));
  }

  /// Continuous camera: every scan adds one dona (or one blok for a pack barcode) at once; the camera
  /// stays open and the strip offers BEKOR to take the last scan back.
  Future<void> _scan() async {
    await Navigator.of(context).push<void>(
      MaterialPageRoute(
        builder: (_) => BarcodeScannerScreen(
          title: 'Inventar — skaner',
          doneLabel: 'TAYYOR',
          onScan: _onScanned,
        ),
      ),
    );
    if (mounted) setState(() {});
  }

  Future<ScanFeedback?> _onScanned(String code) async {
    final found = _c.resolveStocktakeCode(code);
    if (found == null) {
      return const ScanFeedback("Bu kod bo'yicha tovar topilmadi", ok: false);
    }
    final p = found.product;
    if (found.alreadyCounted) {
      return ScanFeedback(
        'Bu DataMatrix kod allaqachon sanalgan: ${p.name}',
        ok: false,
      );
    }
    if (p.isWeighed) {
      return ScanFeedback(
        "${p.name}: o'lchanadigan tovar, miqdorini ro'yxatdan kiriting",
        ok: false,
      );
    }
    final isPack = found.matchedPackBarcode && p.effectivePackQty > 1;
    final packs = isPack ? 1 : 0;
    final units = isPack ? 0 : 1;
    final wasNew = _c.stocktake?.itemFor(p.id) == null;
    final added = await _c.addStocktakeCount(
      product: p,
      packs: packs,
      units: units,
      markingKey: found.markingKey,
    );
    if (!added) {
      return ScanFeedback(
        'Bu DataMatrix kod allaqachon sanalgan: ${p.name}',
        ok: false,
      );
    }
    final item = _c.stocktake?.itemFor(p.id);
    final addedUnits = stocktakeTotalUnits(
      packs: packs,
      units: units,
      packQty: item?.packQty ?? p.effectivePackQty,
    );
    final total = item == null
        ? ''
        : ' (jami ${formatStockPacks(item.countedQty, item.packQty)})';
    final variantLabel = found.variant?.label ?? '';
    final name = variantLabel.isEmpty ? p.name : '${p.name} ($variantLabel)';
    return ScanFeedback(
      '$name  ${isPack ? '+1 blok' : '+1 dona'}$total',
      onUndo: () => _c.undoStocktakeAdd(
        productId: p.id,
        addedUnits: addedUnits,
        markingKey: found.markingKey,
        removeIfEmpty: wasNew,
      ),
    );
  }

  Future<void> _handleScan(StocktakeScan scan) async {
    if (scan.alreadyCounted) {
      _toast(
        'Bu DataMatrix kod allaqachon sanalgan: ${scan.product.name}',
        BariBizColors.danger,
      );
      return;
    }
    final isPack = scan.matchedPackBarcode && scan.product.effectivePackQty > 1;
    // A pack barcode of a 1-piece pack still counts as one unit.
    await _count(
      scan.product,
      packs: isPack ? 1 : 0,
      units: isPack ? 0 : 1,
      markingKey: scan.markingKey,
    );
  }

  Future<void> _count(
    Product product, {
    int packs = 0,
    int units = 0,
    String? markingKey,
  }) async {
    final item = _c.stocktake?.itemFor(product.id);
    final entry = await showStocktakeCountSheet(
      context,
      productName: product.name,
      packQty: item?.packQty ?? product.effectivePackQty,
      alreadyCounted: item?.countedQty,
      initialPacks: packs,
      initialUnits: product.isWeighed ? 0 : units,
      isWeighed: product.isWeighed,
      unit: product.unit == 'dona' ? 'kg' : product.unit,
    );
    if (!mounted || entry == null || _c.stocktake == null) return;
    try {
      await _c.addStocktakeCount(
        product: product,
        packs: entry.packs,
        units: entry.units,
        markingKey: markingKey,
      );
    } catch (e) {
      if (mounted) {
        _toast(e.toString().replaceFirst('Exception: ', ''), BariBizColors.danger);
      }
      return;
    }
    if (!mounted) return;
    _search.clear();
    setState(() {});
  }

  Future<void> _edit(StocktakeItem item) async {
    final (packs, units) = splitToPacksAndUnits(item.countedQty, item.packQty);
    final entry = await showStocktakeCountSheet(
      context,
      productName: item.productName,
      packQty: item.packQty,
      initialPacks: packs,
      initialUnits: units,
      isEdit: true,
      isWeighed: item.isWeighed,
      unit: item.unit,
    );
    if (entry == null) return;
    try {
      await _c.setStocktakeCount(
        item.productId,
        stocktakeTotalUnits(
          packs: entry.packs,
          units: entry.units,
          packQty: item.packQty,
        ),
      );
    } catch (e) {
      if (mounted) {
        _toast(e.toString().replaceFirst('Exception: ', ''), BariBizColors.danger);
      }
    }
  }

  Future<void> _remove(StocktakeItem item) async {
    final ok = await confirmStocktakeAction(
      context,
      title: "Ro'yxatdan olib tashlash",
      content: Text('${item.productName} sanog\'i o\'chirilsinmi?'),
      confirmLabel: "O'chirish",
    );
    if (ok) await _c.removeStocktakeItem(item.productId);
  }

  Future<void> _discard() async {
    final ok = await confirmStocktakeAction(
      context,
      title: 'Sanoqni bekor qilish',
      content: const Text(
        "Barcha sanalgan ma'lumotlar o'chadi. Ombor qoldig'i o'zgarmaydi.",
      ),
      confirmLabel: "O'chirish",
    );
    if (ok) await _c.discardStocktake();
  }

  Future<void> _finish() async {
    final draft = _c.stocktake;
    if (draft == null || _busy) return;
    final ok = await confirmFinishStocktake(
      context,
      draft,
      totalProducts: stockTrackedProducts(_c.products).length,
    );
    if (!ok || !mounted) return;
    setState(() => _busy = true);
    try {
      await _c.finishStocktake();
      if (!mounted) return;
      _toast(
        'Inventarizatsiya saqlandi ✓ POS\'ga yuboriladi',
        BariBizColors.kassaEmerald,
      );
      Navigator.of(context).pop();
    } catch (e) {
      if (mounted) {
        setState(() => _busy = false);
        _toast(
          e.toString().replaceFirst('Exception: ', ''),
          BariBizColors.danger,
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: _c,
      builder: (context, _) {
        final draft = _c.stocktake;
        return Scaffold(
          appBar: AppBar(
            title: const Text(
              'Inventarizatsiya',
              style: TextStyle(fontSize: 18, fontWeight: FontWeight.w900),
            ),
            actions: [
              if (draft != null)
                IconButton(
                  tooltip: 'Sanoqni bekor qilish',
                  icon: const Icon(Icons.delete_outline_rounded),
                  onPressed: _discard,
                ),
            ],
          ),
          body: draft == null ? _buildStart() : _buildCount(draft),
          bottomNavigationBar: draft == null ? null : _buildActions(draft),
        );
      },
    );
  }

  Widget _buildStart() {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(
              Icons.fact_check_rounded,
              size: 56,
              color: BariBizColors.omborOrange,
            ),
            const SizedBox(height: 12),
            const Text(
              "Tovarlarni skanerlab yoki qidirib, blok va donada sanang. "
              "Sanoq yakunlanmaguncha telefonda saqlanib turadi.",
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 16),
            FilledButton.icon(
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(50),
              ),
              onPressed: _c.startStocktake,
              icon: const Icon(Icons.play_arrow_rounded),
              label: const Text('SANOQNI BOSHLASH'),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildCount(StocktakeDraft draft) {
    final query = _search.text.trim().toLowerCase();
    final matches = query.isEmpty
        ? const <Product>[]
        : stockTrackedProducts(
            _c.products,
          ).where((p) => p.matchesQuery(query)).take(30).toList();

    return Column(
      children: [
        if (!_c.isOnline)
          Container(
            width: double.infinity,
            color: BariBizColors.warning.withValues(alpha: 0.16),
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
            child: const Text(
              "Server bilan aloqa yo'q: kutilgan qoldiq eskirgan bo'lishi mumkin. "
              "Imkoni bo'lsa avval sinxronlang.",
              style: TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
            ),
          ),
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 10, 14, 8),
          child: TextField(
            controller: _search,
            decoration: const InputDecoration(
              hintText: 'Tovar nomi yoki shtrix-kod',
              prefixIcon: Icon(Icons.search_rounded),
            ),
            onChanged: (_) => setState(() {}),
            // A hardware (HID) scanner types the code and presses Enter.
            onSubmitted: (v) {
              final found = _c.resolveStocktakeCode(v);
              if (found == null) return;
              _search.clear();
              setState(() {});
              _handleScan(found);
            },
          ),
        ),
        Expanded(
          child: query.isNotEmpty ? _buildMatches(matches) : _buildItems(draft),
        ),
      ],
    );
  }

  Widget _buildMatches(List<Product> matches) {
    if (matches.isEmpty) {
      return const Center(child: Text('Tovar topilmadi'));
    }
    return ListView.builder(
      itemCount: matches.length,
      itemBuilder: (_, i) {
        final p = matches[i];
        return ListTile(
          title: Text(p.name),
          subtitle: Text(p.codeLine),
          trailing: const Icon(Icons.add_circle_outline_rounded),
          onTap: () => _count(p),
        );
      },
    );
  }

  Widget _buildItems(StocktakeDraft draft) {
    if (draft.items.isEmpty) {
      return const Center(child: Text('Hali tovar sanalmadi'));
    }
    return ListView.separated(
      padding: const EdgeInsets.fromLTRB(14, 0, 14, 14),
      itemCount: draft.items.length,
      separatorBuilder: (_, _) => const SizedBox(height: 8),
      itemBuilder: (_, i) {
        final item = draft.items[i];
        return StocktakeItemTile(
          key: ValueKey(item.productId),
          item: item,
          onEdit: () => _edit(item),
          onRemove: () => _remove(item),
        );
      },
    );
  }

  Widget _buildActions(StocktakeDraft draft) {
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 8, 14, 10),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              'Sanaldi: ${draft.items.length} ta • Farq: ${formatSignedUzs(draft.totalDiffValueUzs)}',
              style: const TextStyle(
                fontSize: 13,
                fontWeight: FontWeight.w800,
                fontFeatures: [FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(
                  child: FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: BariBizColors.omborOrange,
                      foregroundColor: Colors.white,
                      minimumSize: const Size.fromHeight(50),
                    ),
                    onPressed: _scan,
                    icon: const Icon(Icons.qr_code_scanner_rounded),
                    label: const Text('SKANERLASH'),
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      minimumSize: const Size.fromHeight(50),
                    ),
                    onPressed: draft.items.isEmpty || _busy ? null : _finish,
                    icon: const Icon(Icons.check_rounded),
                    label: const Text('YAKUNLASH'),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
