// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

class StocktakeScan {
  const StocktakeScan({
    required this.product,
    required this.matchedPackBarcode,
    required this.alreadyCounted,
    this.markingKey,
    this.variant,
  });

  final Product product;

  /// The size / color whose barcode was scanned (counted on its parent [product]), null otherwise.
  final ProductVariant? variant;
  final bool matchedPackBarcode;
  final String? markingKey;

  /// This exact DataMatrix code is already part of the draft.
  final bool alreadyCounted;
}

/// The cached stock counts as fresh for this long after the server last confirmed the catalog.
const Duration kStocktakeFreshFor = Duration(seconds: 60);

/// Stocktake (`Inventarizatsiya`) operations of [AppController].
extension AppControllerStocktake on AppController {
  Future<void> startStocktake() async {
    if (stocktake != null) return;
    stocktake = StocktakeDraft(
      id: generateUniqueId('aud'),
      startedAt: DateTime.now().toUtc().toIso8601String(),
    );
    await _persistStocktake();
    notifyListeners();
    // Expected quantities come from the cache, so refresh it before counting.
    if (_enableLanDiscovery) {
      unawaited(syncAll(silent: true));
    }
  }

  StocktakeScan? resolveStocktakeCode(String raw) {
    final code = parseStocktakeCode(raw);
    final key = code.markingKey;
    final counted = key != null && (stocktake?.hasMarking(key) ?? false);
    // Cafe dishes have no stock to count.
    final countable = stockTrackedProducts(products);
    // A variant barcode (clothing sizes / colors) counts on its parent product.
    final hit = matchProductCode(countable, code.candidates);
    if (hit == null) return null;
    return StocktakeScan(
      product: hit.product,
      matchedPackBarcode: hit.matchedPackBarcode,
      markingKey: key,
      alreadyCounted: counted,
      variant: hit.variant,
    );
  }

  /// Adds `packs * packQty + units` to the counted quantity.
  /// Returns false (and changes nothing) when [markingKey] was already counted.
  Future<bool> addStocktakeCount({
    required Product product,
    required int packs,
    required int units,
    String? markingKey,
  }) async {
    if (stocktake == null) {
      throw Exception('Inventarizatsiya boshlanmagan');
    }
    if (packs < 0 || units < 0) {
      throw Exception("Miqdor manfiy bo'lishi mumkin emas");
    }
    // The server applies `counted - expected` as a delta, so `expected` (read from the cache when a product
    // is counted first) must be the server's stock at that moment: refresh a stale cache first.
    if (stocktake?.itemFor(product.id) == null) {
      await _freshenCatalogForCount();
    }
    final draft = stocktake;
    if (draft == null) {
      throw Exception('Inventarizatsiya boshlanmagan');
    }
    if (markingKey != null && draft.hasMarking(markingKey)) return false;

    final item = draft.itemFor(product.id) ?? _newStocktakeItem(product);
    final added = stocktakeTotalUnits(
      packs: packs,
      units: units,
      packQty: item.packQty,
    );
    if (product.isWeighed && item.countedQty + added > kMaxWeighedGrams) {
      throw Exception(weighedLimitMessage(item.unit));
    }
    stocktake = draft.withItem(
      item.copyWith(
        countedQty: item.countedQty + added,
        markingKeys: [...item.markingKeys, ?markingKey],
      ),
    );
    await _persistStocktake();
    notifyListeners();
    return true;
  }

  /// Takes back one [addStocktakeCount] (the undo of a scan): removes [addedUnits] from the item and
  /// forgets [markingKey]. The item disappears when it was new ([removeIfEmpty]) and nothing is left.
  Future<void> undoStocktakeAdd({
    required String productId,
    required int addedUnits,
    String? markingKey,
    bool removeIfEmpty = false,
  }) async {
    final draft = stocktake;
    final item = draft?.itemFor(productId);
    if (draft == null || item == null) return;
    final left = item.countedQty - addedUnits;
    if (removeIfEmpty && left <= 0) {
      stocktake = draft.without(productId);
    } else {
      stocktake = draft.withItem(
        item.copyWith(
          countedQty: left < 0 ? 0 : left,
          markingKeys: [
            for (final k in item.markingKeys)
              if (k != markingKey) k,
          ],
        ),
      );
    }
    await _persistStocktake();
    notifyListeners();
  }

  /// Best-effort refresh of the cached stock before a product is counted for the first time. Skipped
  /// offline, when auto-sync is off, or when the cache was confirmed by the server a moment ago.
  Future<void> _freshenCatalogForCount() async {
    if (!_enableLanDiscovery || !isOnline) return;
    final at = lastCatalogPullAt;
    if (at != null && DateTime.now().difference(at) < kStocktakeFreshFor) return;
    try {
      await syncAll(silent: true).timeout(const Duration(seconds: 12));
    } catch (_) {
      // Offline or slow: count against the cache (the screen already warns about a stale stock).
    }
  }

  StocktakeItem _newStocktakeItem(Product product) {
    final current = products.firstWhere(
      (p) => p.id == product.id,
      orElse: () => product,
    );
    return StocktakeItem(
      productId: current.id,
      productName: current.name,
      barcode: current.barcode,
      packQty: current.effectivePackQty,
      expectedQty: current.stockQty,
      countedQty: 0,
      unitCost: current.costPrice,
      isWeighed: current.isWeighed,
      unit: current.unit == 'dona' ? 'kg' : current.unit,
    );
  }

  /// Corrects an already counted line (replaces the quantity).
  Future<void> setStocktakeCount(String productId, int countedQty) async {
    final draft = stocktake;
    final item = draft?.itemFor(productId);
    if (draft == null || item == null || countedQty < 0) return;
    if (item.isWeighed && countedQty > kMaxWeighedGrams) {
      throw Exception(weighedLimitMessage(item.unit));
    }
    stocktake = draft.withItem(item.copyWith(countedQty: countedQty));
    await _persistStocktake();
    notifyListeners();
  }

  Future<void> removeStocktakeItem(String productId) async {
    final draft = stocktake;
    if (draft == null) return;
    stocktake = draft.without(productId);
    await _persistStocktake();
    notifyListeners();
  }

  Future<void> discardStocktake() async {
    stocktake = null;
    await _persistStocktake();
    notifyListeners();
  }

  /// Queues one `inventory_audit` event. Like the servers, the cached stock moves by
  /// `counted - expected`; products that were not counted are left untouched.
  Future<void> finishStocktake() async {
    final draft = stocktake;
    if (draft == null || draft.items.isEmpty) {
      throw Exception("Hali birorta tovar sanalmadi");
    }
    final nowIso = DateTime.now().toUtc().toIso8601String();
    final title = 'Inventarizatsiya ${formatTashkentDateTime(nowIso)}';
    final payload = draft.toAuditPayload(
      title: title,
      auditorName: auditorName,
      totalProducts: stockTrackedProducts(products).length,
      createdAt: nowIso,
    );

    // All in-memory changes happen before the first await, so a background sync sees them together.
    stocktake = null;
    products = products.map((p) {
      final item = draft.itemFor(p.id);
      if (item == null || item.diffQty == 0) return p;
      // No clamping: the server and the kassas apply the same delta and may go negative (protocol v2.1).
      return p.copyWith(stockQty: p.stockQty + item.diffQty, updatedAt: nowIso);
    }).toList();
    outbox.add(
      PendingOutboxEvent(
        id: 'ev-${draft.id}',
        eventType: 'inventory_audit',
        entityId: draft.id,
        payload: payload,
        createdAt: nowIso,
      ),
    );
    movements.insert(
      0,
      WarehouseMovement(
        id: 'au-${draft.id}',
        kind: 'inventar',
        productId: draft.id,
        productName: title,
        barcode: '',
        qtyDelta: draft.items.length,
        totalUzs: draft.totalDiffValueUzs,
        note: 'Tafovut: ${draft.discrepancyCount} ta tovar',
        actor: auditorName,
        createdAt: nowIso,
        synced: false,
      ),
    );

    // Outbox first: if the app dies here, the leftover draft is recognised on load and dropped.
    await _persistOutbox();
    await _persistMovements();
    await _persistCatalog();
    await _persistStocktake();
    notifyListeners();
    if (_enableLanDiscovery) {
      unawaited(syncAll(silent: true));
    }
  }

  Future<void> _persistStocktake() async {
    final draft = stocktake;
    if (draft == null) {
      await _prefs?.remove(_kStocktake);
    } else {
      await _prefs?.setString(_kStocktake, jsonEncode(draft.toJson()));
    }
  }
}
