// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

/// catalog operations of [AppController] (moved out of app_controller.dart, no behaviour change).
extension AppControllerCatalog on AppController {
  BarcodeLookupResult? findProductByScannedCode(
    String rawCode, {
    bool allowNameFallback = false,
  }) {
    final parsed = parseScannerCode(rawCode);
    if (parsed.barcode.isEmpty) return null;

    // GS1 codes are tried as EAN-13, GTIN-14, UPC-A and EAN-8 (the catalog may store the short form).
    for (final code in parsed.lookupCodes) {
      for (final p in products) {
        if (p.barcode == code) {
          return BarcodeLookupResult(
            product: p,
            matchedPackBarcode: false,
            markingCode: parsed.markingCode,
          );
        }
        if (p.packBarcode != null && p.packBarcode == code) {
          return BarcodeLookupResult(
            product: p,
            matchedPackBarcode: true,
            markingCode: parsed.markingCode,
          );
        }
      }
    }

    if (allowNameFallback) {
      final q = parsed.barcode.toLowerCase();
      for (final p in products) {
        if (p.name.toLowerCase().contains(q)) {
          return BarcodeLookupResult(
            product: p,
            matchedPackBarcode: false,
            markingCode: parsed.markingCode,
          );
        }
      }
    }
    return null;
  }

  Future<Product> upsertProduct({
    String? id,
    required String name,
    required String barcode,
    String? packBarcode,
    required String category,
    required int packQty,
    required int stockQty,
    required int minStockQty,
    required int costPrice,
    required int salePrice,
    int? packSalePrice,
    required bool isMarked,
    String? unit,
    // Cafe mode only (the "Qoldiqsiz (taom)" switch was shown): sent as `track_stock`. Null = not sent,
    // the product keeps what it had, so a shop's payload stays exactly as before.
    bool? trackStock,
    int? baseStockQty,
    int? minQty,
    int? maxQty,
  }) async {
    final cleanName = name.trim().replaceAll(RegExp(r'\s+'), ' ');
    if (cleanName.length < 2) {
      throw Exception(
        "Mahsulot nomi kamida 2 ta belgidan iborat bo'lishi kerak",
      );
    }
    final cleanBarcode = barcode.trim().isEmpty
        ? _newInternalBarcode()
        : barcode.trim();
    if (cleanBarcode.length < 3 || cleanBarcode.contains(RegExp(r'\s'))) {
      throw Exception(
        "Shtrix-kod kamida 3 ta belgi va bo'sh joysiz bo'lishi kerak",
      );
    }
    final cleanPackBc = packBarcode?.trim().isEmpty == true
        ? null
        : packBarcode?.trim();
    if (cleanPackBc != null && cleanPackBc == cleanBarcode) {
      throw Exception(
        "Blok shtrix-kodi dona shtrix-kodi bilan bir xil bo'lishi mumkin emas",
      );
    }
    final pq = packQty < 1 ? 1 : packQty;
    if (stockQty < 0) {
      throw Exception("Qoldiq soni manfiy bo'lishi mumkin emas");
    }
    if (costPrice < 0) {
      throw Exception("Kelish narxi manfiy bo'lishi mumkin emas");
    }
    if (salePrice <= 0) {
      throw Exception("Sotish narxi 0 dan katta bo'lishi shart");
    }
    if (costPrice > 0 && salePrice < costPrice) {
      throw Exception("Sotish narxi kelish narxidan kam bo'lishi mumkin emas");
    }
    if (packSalePrice != null &&
        packSalePrice > 0 &&
        costPrice > 0 &&
        packSalePrice < costPrice * pq) {
      throw Exception(
        "Blok sotish narxi blok kelish narxidan kam bo'lishi mumkin emas",
      );
    }

    final nowIso = DateTime.now().toUtc().toIso8601String();
    var existingIdx = id == null ? -1 : products.indexWhere((p) => p.id == id);
    if (existingIdx == -1) {
      existingIdx = products.indexWhere((p) => p.barcode == cleanBarcode);
    }
    final prev = existingIdx >= 0 ? products[existingIdx] : null;
    // No unit given (old callers) keeps the product's unit. Quantities change scale with the unit,
    // so a product that has stock keeps its unit.
    final newUnit = unit == null
        ? (prev?.unit ?? 'dona')
        : normalizeUnit(unit);
    if (prev != null && prev.unit != newUnit && prev.stockQty != 0) {
      throw Exception("Qoldig'i bor tovarning birligini o'zgartirib bo'lmaydi");
    }
    final measured = isMeasuredUnit(newUnit);
    // Cafe dish (no stock tracking): its stock is never edited by hand, so no `stock_adjust` is queued.
    final tracksStock = trackStock ?? prev?.trackStock ?? true;
    // Manual stock correction of an existing product: the change is a signed delta against what the
    // form was showing, so a sale that arrived while the form was open is not overwritten.
    final stockDelta = (prev != null && !measured && tracksStock)
        ? stockQty - (baseStockQty ?? prev.stockQty)
        : 0;
    final newStock = prev != null
        ? (measured ? stockQty : prev.stockQty + stockDelta)
        // A new cafe dish has no stock (no initial `stock_adjust`).
        : (tracksStock ? stockQty : 0);
    final prodId = existingIdx >= 0
        ? products[existingIdx].id
        : (id ?? generateUniqueId('prod'));
    final createdAt = existingIdx >= 0
        ? products[existingIdx].createdAt
        : nowIso;

    final product = Product(
      id: prodId,
      name: cleanName,
      barcode: cleanBarcode,
      packBarcode: measured ? null : cleanPackBc,
      category: category.trim().isEmpty ? 'Ichimliklar' : category.trim(),
      packQty: measured ? 1 : pq,
      // A measured product's stock moves only through intake/writeoff/stocktake, never a metadata edit.
      stockQty: measured
          ? (prev != null && prev.isWeighed ? prev.stockQty : 0)
          : newStock,
      minStockQty: minStockQty < 0 ? 0 : minStockQty,
      costPrice: costPrice,
      salePrice: salePrice,
      packSalePrice: (!measured && packSalePrice != null && packSalePrice > 0)
          ? packSalePrice
          : null,
      isMarked: isMarked,
      isActive: true,
      createdAt: createdAt,
      updatedAt: nowIso,
      sku: prev?.sku,
      isWeighed: measured,
      unit: newUnit,
      expiryDate: prev?.expiryDate,
      expiryDays: prev?.expiryDays,
      trackStock: tracksStock,
      // Not given (old callers, quick price edit) keeps what the product has.
      minQty: (minQty ?? prev?.minQty ?? 0) < 0 ? 0 : (minQty ?? prev?.minQty ?? 0),
      maxQty: (maxQty ?? prev?.maxQty ?? 0) < 0 ? 0 : (maxQty ?? prev?.maxQty ?? 0),
    );

    final isNewProduct = existingIdx < 0;
    if (existingIdx >= 0) {
      products[existingIdx] = product;
    } else {
      products.add(product);
      products.sort((a, b) => a.name.compareTo(b.name));
    }

    final evId = 'ev-${generateUniqueId("pu")}';
    outbox.add(
      PendingOutboxEvent(
        id: evId,
        eventType: 'product_upsert',
        entityId: product.id,
        // Stock moves only through events (v2.1): a new product is sent with stock_qty 0 and its initial
        // stock follows as a `stock_adjust`; edits never carry stock_qty.
        payload: _withTrackStock(
          isNewProduct
              ? (_upsertPayload(product)..['stock_qty'] = 0)
              // An edit sends is_active only when it really changes it (reactivating an archived product);
              // otherwise a stale phone could un-archive a product another device archived.
              : _editPayload(product, reactivates: prev != null && !prev.isActive),
          trackStock,
        ),
        createdAt: nowIso,
      ),
    );
    if (isNewProduct && product.stockQty != 0) {
      final adjId = generateUniqueId('adj');
      outbox.add(
        PendingOutboxEvent(
          id: 'ev-$adjId',
          eventType: 'stock_adjust',
          entityId: adjId,
          payload: {
            'id': adjId,
            'product_id': product.id,
            'barcode': product.barcode,
            'delta_base': product.stockQty,
            'reason': 'initial',
            'created_by': auditorName,
            'created_at': nowIso,
          },
          createdAt: nowIso,
        ),
      );
    }
    if (!isNewProduct && stockDelta != 0) {
      // Stock moves only through events (v2.1): without this the next catalog pull would silently undo
      // the correction.
      final adjId = generateUniqueId('adj');
      outbox.add(
        PendingOutboxEvent(
          id: 'ev-$adjId',
          eventType: 'stock_adjust',
          entityId: adjId,
          payload: {
            'id': adjId,
            'product_id': product.id,
            'barcode': product.barcode,
            'delta_base': stockDelta,
            'reason': 'manual',
            'created_by': auditorName,
            'created_at': nowIso,
          },
          createdAt: nowIso,
        ),
      );
    }
    movements.insert(
      0,
      WarehouseMovement(
        id: evId,
        kind: isNewProduct ? 'yangi_tovar' : 'kirim',
        isWeighed: product.isWeighed,
        unit: product.unit == 'dona' ? 'kg' : product.unit,
        productId: product.id,
        productName: product.name,
        barcode: product.barcode,
        qtyDelta: isNewProduct ? product.stockQty : stockDelta,
        totalUzs: isNewProduct
            ? product.valueOf(product.stockQty, product.costPrice)
            : 0,
        note: isNewProduct
            ? 'Yangi tovar (${product.category})'
            : (stockDelta != 0
                  ? "Qoldiq qo'lda o'zgartirildi"
                  : "Tovar ma'lumotlari yangilandi"),
        actor: auditorName,
        createdAt: nowIso,
        synced: false,
      ),
    );

    // Outbox first: whatever the user saw as "saved" must be in the durable queue before the rest.
    await _persistOutbox();
    await _persistMovements();
    await _persistCatalog();
    notifyListeners();
    if (_enableLanDiscovery) {
      unawaited(syncAll(silent: true));
    }
    return product;
  }

  /// A fresh internal EAN-13 that no known product (unit or pack barcode) uses.
  String _newInternalBarcode() {
    final used = <String>{};
    for (final p in products) {
      used.add(p.barcode);
      final pb = p.packBarcode;
      if (pb != null) used.add(pb);
    }
    return generateInternalBarcode(used.contains);
  }

  /// `product_upsert` payload: the expiry fields are derived by the server from deliveries, never sent.
  /// `track_stock` is added only by [_withTrackStock] (absent = keep / true on the servers).
  /// Variants are managed on the kassa, never sent from the phone.
  Map<String, dynamic> _upsertPayload(Product p) =>
      p.toJson()
        ..remove('expiry_date')
        ..remove('expiry_days')
        ..remove('track_stock')
        ..remove('variants');

  Map<String, dynamic> _withTrackStock(
    Map<String, dynamic> payload,
    bool? trackStock,
  ) {
    if (trackStock != null) payload['track_stock'] = trackStock;
    return payload;
  }

  /// `product_upsert` payload of an edit of an existing product: no `stock_qty`, and `is_active` only when
  /// the edit really changes it (reactivation).
  Map<String, dynamic> _editPayload(
    Product product, {
    required bool reactivates,
  }) {
    final m = _upsertPayload(product)..remove('stock_qty');
    if (!reactivates) m.remove('is_active');
    return m;
  }

  Future<void> deleteProduct(Product product) async {
    final nowIso = DateTime.now().toUtc().toIso8601String();
    final archived = product.copyWith(isActive: false, updatedAt: nowIso);

    products.removeWhere((p) => p.id == product.id);

    final evId = 'ev-${generateUniqueId("del")}';
    outbox.add(
      PendingOutboxEvent(
        id: evId,
        eventType: 'product_upsert',
        entityId: product.id,
        // Archiving must not carry an absolute stock_qty (stock moves only through events).
        payload: _upsertPayload(archived)..remove('stock_qty'),
        createdAt: nowIso,
      ),
    );
    movements.insert(
      0,
      WarehouseMovement(
        id: evId,
        kind: 'ochirildi',
        productId: product.id,
        productName: product.name,
        barcode: product.barcode,
        qtyDelta: -product.stockQty,
        totalUzs: 0,
        note: "Ombordan o'chirildi",
        actor: auditorName,
        createdAt: nowIso,
        synced: false,
      ),
    );

    await _persistOutbox();
    await _persistMovements();
    await _persistCatalog();
    notifyListeners();
    if (_enableLanDiscovery) {
      unawaited(syncAll(silent: true));
    }
  }

  Future<void> recordWriteoff({
    required Product product,
    required int qtyBase,
    required String reason,
  }) async {
    if (qtyBase <= 0) {
      throw Exception("Spisaniye miqdori 0 dan katta bo'lishi kerak");
    }
    if (product.isWeighed && qtyBase > kMaxWeighedGrams) {
      throw Exception(weighedLimitMessage(product.unit));
    }
    if (qtyBase > product.stockQty) {
      throw Exception(
        "Omborda yetarli qoldiq yo'q (omborda: ${product.formatQty(product.stockQty)})",
      );
    }
    final nowIso = DateTime.now().toUtc().toIso8601String();
    final writeoffId = generateUniqueId('wo');
    final nextStock = product.stockQty - qtyBase;

    products = products.map((p) {
      if (p.id != product.id) return p;
      return p.copyWith(stockQty: nextStock, updatedAt: nowIso);
    }).toList();

    outbox.add(
      PendingOutboxEvent(
        id: 'ev-$writeoffId',
        eventType: 'writeoff',
        entityId: writeoffId,
        payload: {
          'id': writeoffId,
          'product_id': product.id,
          'product_name': product.name,
          'barcode': product.barcode,
          'qty_base': qtyBase,
          'unit_cost': product.costPrice,
          'total_loss': product.valueOf(qtyBase, product.costPrice),
          'reason': reason.trim().isEmpty ? 'Yaroqsiz / singan' : reason.trim(),
          'created_by': auditorName,
          'created_at': nowIso,
        },
        createdAt: nowIso,
      ),
    );

    movements.insert(
      0,
      WarehouseMovement(
        id: 'wo-$writeoffId',
        kind: 'spisaniye',
        isWeighed: product.isWeighed,
        unit: product.unit == 'dona' ? 'kg' : product.unit,
        productId: product.id,
        productName: product.name,
        barcode: product.barcode,
        qtyDelta: -qtyBase,
        totalUzs: -product.valueOf(qtyBase, product.costPrice),
        note: reason.trim().isEmpty ? 'Yaroqsiz / singan' : reason.trim(),
        actor: auditorName,
        createdAt: nowIso,
        synced: false,
      ),
    );

    await _persistOutbox();
    await _persistMovements();
    await _persistCatalog();
    notifyListeners();
    if (_enableLanDiscovery) {
      unawaited(syncAll(silent: true));
    }
  }

  Future<void> recordQuickIntake({
    required Product product,
    required String supplierName,
    required int packsQty,
    required int unitsQty,
    required bool enteredAsPackCost,
    required int enteredPrice,
    required int paidUzs,
    String notes = '',
    String? expiryDate,
  }) async {
    await _applyIntakes([
      _IntakeLine(
        intakeId: generateUniqueId('in'),
        product: product,
        packsQty: packsQty,
        unitsQty: unitsQty,
        enteredAsPackCost: enteredAsPackCost,
        enteredPrice: enteredPrice,
        paidUzs: paidUzs,
        expiryDate: expiryDate,
      ),
    ], supplierName: supplierName, notes: notes);
  }

  /// Approves an AI receipt: one normal `stock_intake` per line through the same path as manual intake.
  /// Idempotent: a line whose [ReceiptIntakeLine.intakeId] already exists is skipped, so a double tap or a
  /// retry never books twice. All lines are validated BEFORE anything is written.
  Future<int> recordReceiptIntake({
    required List<ReceiptIntakeLine> lines,
    required String supplierName,
    String notes = '',
  }) async {
    final done = {for (final m in movements) m.id};
    final todo = [
      for (final l in lines)
        if (!done.contains('in-${l.intakeId}'))
          _IntakeLine(
            intakeId: l.intakeId,
            product: l.product,
            packsQty: l.packsQty,
            unitsQty: l.unitsQty,
            enteredAsPackCost: l.enteredAsPackCost,
            enteredPrice: l.enteredPrice,
            paidUzs: -1, // paid in full
          ),
    ];
    if (todo.isEmpty) return 0;
    await _applyIntakes(todo, supplierName: supplierName, notes: notes);
    return todo.length;
  }

  Future<void> _applyIntakes(
    List<_IntakeLine> lines, {
    required String supplierName,
    required String notes,
  }) async {
    final nowIso = DateTime.now().toUtc().toIso8601String();
    final supplier = supplierName.trim().isEmpty
        ? "Umumiy ta'minotchi"
        : supplierName.trim();
    // Validate everything first so a bad line leaves the stock untouched.
    final calcs = <IntakeCalc>[];
    final paids = <int>[];
    for (final l in lines) {
      final calc = calcIntake(
        product: l.product,
        packsQty: l.packsQty,
        unitsQty: l.unitsQty,
        enteredAsPackCost: l.enteredAsPackCost,
        enteredPrice: l.enteredPrice,
        paidUzs: l.paidUzs < 0 ? 0 : l.paidUzs,
      );
      calcs.add(calc);
      final paid = l.paidUzs < 0 ? calc.totalCost : l.paidUzs;
      paids.add(paid);
    }

    final byId = {for (final p in products) p.id: p};
    for (var i = 0; i < lines.length; i++) {
      final l = lines[i];
      final calc = calcs[i];
      final cur = byId[l.product.id] ?? l.product;
      byId[l.product.id] = cur.copyWith(
        stockQty: cur.stockQty + calc.totalBaseQty,
        costPrice: calc.unitCost > 0 ? calc.unitCost : cur.costPrice,
        updatedAt: nowIso,
        expiryDate: _cleanExpiry(l.expiryDate),
      );
    }
    products = products.map((p) => byId[p.id] ?? p).toList();

    for (var i = 0; i < lines.length; i++) {
      final l = lines[i];
      final calc = calcs[i];
      outbox.add(
        PendingOutboxEvent(
          id: 'ev-${l.intakeId}',
          eventType: 'stock_intake',
          entityId: l.intakeId,
          payload: buildIntakePayload(
            intakeId: l.intakeId,
            product: l.product,
            supplierName: supplier,
            packsQty: l.packsQty,
            unitsQty: l.unitsQty,
            calc: calc,
            paidUzs: paids[i],
            notes: notes,
            createdBy: auditorName,
            createdAt: nowIso,
            expiryDate: _cleanExpiry(l.expiryDate),
          ),
          createdAt: nowIso,
        ),
      );
      movements.insert(
        0,
        WarehouseMovement(
          id: 'in-${l.intakeId}',
          kind: 'kirim',
          isWeighed: l.product.isWeighed,
          unit: l.product.unit == 'dona' ? 'kg' : l.product.unit,
          productId: l.product.id,
          productName: l.product.name,
          barcode: l.product.barcode,
          qtyDelta: calc.totalBaseQty,
          totalUzs: calc.totalCost,
          note: supplier,
          actor: auditorName,
          createdAt: nowIso,
          synced: false,
        ),
      );
    }
    // Outbox first (see upsertProduct): the event must be durable before the cache that shows it.
    await _persistOutbox();
    await _persistMovements();
    await _persistCatalog();
    await rememberSupplierName(supplier);
    notifyListeners();
    if (_enableLanDiscovery) {
      unawaited(syncAll(silent: true));
    }
  }

  /// Books a whole delivery session: one normal `stock_intake` per line (same events as manual intake),
  /// all validated before anything is written. [paidInFull] false books every line as debt.
  /// Idempotent per line id. Returns how many lines were booked.
  Future<int> recordDeliverySession({
    required List<DeliveryLine> lines,
    required String supplierName,
    bool paidInFull = true,
  }) async {
    final done = {for (final m in movements) m.id};
    final todo = [
      for (final l in lines)
        if (!done.contains('in-${l.intakeId}'))
          _IntakeLine(
            intakeId: l.intakeId,
            product: l.product,
            packsQty: l.packs,
            unitsQty: l.units,
            enteredAsPackCost: l.enteredAsPackCost,
            enteredPrice: l.enteredPrice,
            paidUzs: paidInFull ? -1 : 0,
          ),
    ];
    if (todo.isEmpty) return 0;
    await _applyIntakes(todo, supplierName: supplierName, notes: '');
    return todo.length;
  }

  /// Quick price change (sale price and optional pack price) of an existing product through the normal
  /// `product_upsert` path. Stock is never touched.
  Future<Product> updateProductPrices(
    Product product, {
    required int salePrice,
    int? packSalePrice,
  }) {
    final cur = products.firstWhere(
      (p) => p.id == product.id,
      orElse: () => product,
    );
    return upsertProduct(
      id: cur.id,
      name: cur.name,
      barcode: cur.barcode,
      packBarcode: cur.packBarcode,
      category: cur.category,
      packQty: cur.packQty,
      stockQty: cur.stockQty,
      baseStockQty: cur.stockQty,
      minStockQty: cur.minStockQty,
      costPrice: cur.costPrice,
      salePrice: salePrice,
      packSalePrice: packSalePrice,
      isMarked: cur.isMarked,
      unit: cur.unit,
    );
  }
}

class _IntakeLine {
  const _IntakeLine({
    required this.intakeId,
    required this.product,
    required this.packsQty,
    required this.unitsQty,
    required this.enteredAsPackCost,
    required this.enteredPrice,
    required this.paidUzs,
    this.expiryDate,
  });
  final String intakeId;
  final Product product;
  final int packsQty;
  final int unitsQty;
  final bool enteredAsPackCost;
  final int enteredPrice;

  /// -1 = paid in full.
  final int paidUzs;

  /// Optional `YYYY-MM-DD` expiry of this delivery.
  final String? expiryDate;
}

/// A valid `YYYY-MM-DD` expiry or null (empty / garbage is "no expiry").
String? _cleanExpiry(String? raw) => raw == null ? null : parseExpiryDate(raw);
