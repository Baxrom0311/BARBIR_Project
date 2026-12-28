// ignore_for_file: invalid_use_of_protected_member
part of 'warehouse_screen.dart';

/// Product actions of the warehouse screen: scan, edit, intake, writeoff, delete.
extension WarehouseActions on WarehouseScreenState {
  /// The SKANER button menu: delivery session (continuous scan), single scan, invoice photo (AI).
  Future<void> openScanMenu() async {
    final choice = await showModalBottomSheet<int>(
      context: context,
      useSafeArea: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      builder: (ctx) => Padding(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 18),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ListTile(
              key: const Key('scan-menu-session'),
              contentPadding: EdgeInsets.zero,
              leading: const CircleAvatar(
                backgroundColor: BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                child: Icon(Icons.local_shipping_outlined),
              ),
              title: const Text(
                'Kirim sessiyasi',
                style: TextStyle(fontWeight: FontWeight.w800),
              ),
              subtitle: const Text(
                "Ta'minotchi bir marta, ketma-ket skaner, bitta tasdiq",
                style: TextStyle(fontSize: 11.5),
              ),
              onTap: () => Navigator.of(ctx).pop(0),
            ),
            ListTile(
              key: const Key('scan-menu-single'),
              contentPadding: EdgeInsets.zero,
              leading: CircleAvatar(
                backgroundColor: Theme.of(ctx).colorScheme.surfaceContainerHigh,
                foregroundColor: Theme.of(ctx).colorScheme.onSurface,
                child: const Icon(Icons.qr_code_scanner_rounded),
              ),
              title: const Text(
                'Bitta tovarni skanerlash',
                style: TextStyle(fontWeight: FontWeight.w700),
              ),
              subtitle: const Text(
                "Mavjud tovar: kirim; yangi shtrix-kod: yangi tovar",
                style: TextStyle(fontSize: 11.5),
              ),
              onTap: () => Navigator.of(ctx).pop(1),
            ),
            ListTile(
              key: const Key('receipt_ai_button'),
              contentPadding: EdgeInsets.zero,
              leading: CircleAvatar(
                backgroundColor: BariBizColors.omborOrange.withValues(
                  alpha: 0.14,
                ),
                foregroundColor: BariBizColors.omborOrange,
                child: const Icon(Icons.auto_awesome_rounded),
              ),
              title: const Text(
                'Chekdan kirim (AI)',
                style: TextStyle(fontWeight: FontWeight.w700),
              ),
              subtitle: const Text(
                'Qog\'oz nakladnoy rasmini o\'qiydi',
                style: TextStyle(fontSize: 11.5),
              ),
              onTap: () => Navigator.of(ctx).pop(2),
            ),
          ],
        ),
      ),
    );
    if (!mounted || choice == null) return;
    switch (choice) {
      case 0:
        await Navigator.of(context).push<bool>(
          MaterialPageRoute(
            builder: (_) => DeliverySessionScreen(controller: widget.controller),
          ),
        );
      case 1:
        await scanForIntake();
      case 2:
        await Navigator.of(context).push<bool>(
          MaterialPageRoute(
            builder: (_) => ReceiptEntryScreen(controller: widget.controller),
          ),
        );
    }
  }

  Future<void> _openQuickPrice(Product product) async {
    final res = await showModalBottomSheet<QuickPriceResult>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => QuickPriceSheet(product: product),
    );
    if (!mounted || res == null) return;
    try {
      final saved = await widget.controller.updateProductPrices(
        product,
        salePrice: res.salePrice,
        packSalePrice: res.packSalePrice,
      );
      if (mounted) {
        final note = widget.controller.isOnline
            ? "POS'ga yuborildi"
            : "oflayn saqlandi, POS'ga avto-ketadi";
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.kassaEmerald,
            content: Text(
              "${saved.name}: narx ${formatUzs(saved.salePrice)} so'm ($note)",
            ),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.danger,
            content: Text(e.toString().replaceFirst('Exception: ', '')),
          ),
        );
      }
    }
  }

  Future<void> scanForIntake() async {
    final code = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        builder: (_) =>
            const BarcodeScannerScreen(title: 'Ombor — Shtrix-kod skaner'),
      ),
    );
    if (!mounted || code == null || code.isEmpty) return;
    final found = widget.controller.findProductByScannedCode(code);
    if (found == null) {
      // Unknown barcode -> open New Product form pre-filled with the scanned barcode!
      final parsed = parseScannerCode(code);
      final cleanBc = parsed.barcode.isNotEmpty ? parsed.barcode : code.trim();
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            'Yangi shtrix-kod ($cleanBc) — tovar qo\'shish ochildi',
          ),
          backgroundColor: BariBizColors.omborOrange,
        ),
      );
      await _openProductForm(initialBarcode: cleanBc);
      return;
    }
    if (found.product.isDish) {
      // A cafe dish has no stock: there is nothing to receive, open its card instead.
      await _openProductForm(existing: found.product);
      return;
    }
    await _openIntake(found.product);
  }

  Future<void> _openProductActions(Product product) async {
    final variants = widget.controller.hasModule('variants')
        ? product.activeVariants
        : const <ProductVariant>[];
    await showModalBottomSheet<void>(
      context: context,
      useSafeArea: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      // Scrolls when a product has many sizes / colors.
      builder: (ctx) => SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 18),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Center(
              child: Container(
                width: 36,
                height: 4,
                decoration: BoxDecoration(
                  color: BariBizColors.lightBorder,
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
            ),
            const SizedBox(height: 12),
            Text(
              product.name,
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w900),
            ),
            const SizedBox(height: 2),
            Text(
              product.isDish
                  ? '${product.barcode} • Taom (qoldiqsiz)'
                  : '${product.barcode} • Qoldiq: ${product.stockDetailLabel}',
              style: TextStyle(
                fontSize: 12,
                color: Theme.of(ctx).colorScheme.onSurfaceVariant,
              ),
            ),
            if (variants.isNotEmpty) _variantsSection(ctx, product, variants),
            const SizedBox(height: 14),
            if (!product.isDish)
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: const CircleAvatar(
                backgroundColor: BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                child: Icon(Icons.add_rounded),
              ),
              title: const Text(
                'Kirim (Prihod) qo\'shish',
                style: TextStyle(fontWeight: FontWeight.w800),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _openIntake(product);
              },
            ),
            ListTile(
              key: const Key('action-price'),
              contentPadding: EdgeInsets.zero,
              leading: CircleAvatar(
                backgroundColor: BariBizColors.kassaEmerald.withValues(
                  alpha: 0.14,
                ),
                foregroundColor: BariBizColors.kassaEmerald,
                child: const Icon(Icons.sell_outlined),
              ),
              title: const Text(
                "Narxni o'zgartirish",
                style: TextStyle(fontWeight: FontWeight.w700),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _openQuickPrice(product);
              },
            ),
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: CircleAvatar(
                backgroundColor: Theme.of(ctx).colorScheme.surfaceContainerHigh,
                foregroundColor: Theme.of(ctx).colorScheme.onSurface,
                child: const Icon(Icons.edit_outlined),
              ),
              title: const Text(
                'Tovarni tahrirlash',
                style: TextStyle(fontWeight: FontWeight.w700),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _openProductForm(existing: product);
              },
            ),
            if (!product.isDish)
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: CircleAvatar(
                backgroundColor: BariBizColors.omborOrange.withValues(
                  alpha: 0.14,
                ),
                foregroundColor: BariBizColors.omborOrange,
                child: const Icon(Icons.remove_circle_outline_rounded),
              ),
              title: const Text(
                'Spisaniye (hisobdan chiqarish)',
                style: TextStyle(fontWeight: FontWeight.w700),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _openWriteoff(product);
              },
            ),
            const Divider(height: 12),
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: CircleAvatar(
                backgroundColor: BariBizColors.danger.withValues(alpha: 0.14),
                foregroundColor: BariBizColors.danger,
                child: const Icon(Icons.delete_outline_rounded),
              ),
              title: const Text(
                "Tovarni o'chirish",
                style: TextStyle(
                  fontWeight: FontWeight.w800,
                  color: BariBizColors.danger,
                ),
              ),
              subtitle: const Text(
                "Ombordan olib tashlash (POS bilan sinxronlanadi)",
                style: TextStyle(fontSize: 11.5),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _confirmDeleteProduct(product);
              },
            ),
          ],
        ),
      ),
    );
  }

  /// Read-only `Variantlar` list of the product sheet: label, barcode, effective price and stock per row.
  Widget _variantsSection(
    BuildContext ctx,
    Product product,
    List<ProductVariant> variants,
  ) {
    final muted = Theme.of(ctx).colorScheme.onSurfaceVariant;
    return Padding(
      padding: const EdgeInsets.only(top: 12),
      child: Column(
        key: const Key('product-variants'),
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Variantlar (${variants.length})',
            style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w800),
          ),
          const SizedBox(height: 4),
          for (final v in variants)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 5),
              child: Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          v.label.isEmpty ? product.name : v.label,
                          style: const TextStyle(fontWeight: FontWeight.w700),
                        ),
                        if (v.barcode.isNotEmpty)
                          Text(
                            v.barcode,
                            style: TextStyle(fontSize: 11.5, color: muted),
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(width: 8),
                  Column(
                    crossAxisAlignment: CrossAxisAlignment.end,
                    children: [
                      Text(
                        "${formatUzs(v.effectivePrice(product.salePrice))} so'm",
                        style: const TextStyle(
                          fontWeight: FontWeight.w700,
                          fontFeatures: [FontFeature.tabularFigures()],
                        ),
                      ),
                      Text(
                        '${v.stockQty} dona',
                        style: TextStyle(
                          fontSize: 11.5,
                          color: v.stockQty <= 0 ? BariBizColors.danger : muted,
                          fontFeatures: const [FontFeature.tabularFigures()],
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }

  Future<void> _confirmDeleteProduct(Product product) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text(
          "Tovarni o'chirish",
          style: TextStyle(fontWeight: FontWeight.w900),
        ),
        content: Text(
          "\"${product.name}\" (${product.barcode}) ombordan o'chirilsinmi?\n\nEski sotuv cheklari saqlanib qoladi, lekin tovar katalogdan olib tashlanadi.",
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Bekor qilish'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: BariBizColors.danger,
              foregroundColor: Colors.white,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text("Ha, o'chirish"),
          ),
        ],
      ),
    );
    if (!mounted || confirmed != true) return;
    await widget.controller.deleteProduct(product);
    if (mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          backgroundColor: BariBizColors.danger,
          content: Text("Tovar o'chirildi: ${product.name} ✓"),
        ),
      );
    }
  }

  Future<Product> _saveProductResult(ProductFormResult res) {
    return widget.controller.upsertProduct(
      id: res.id,
      name: res.name,
      barcode: res.barcode,
      packBarcode: res.packBarcode,
      category: res.category,
      packQty: res.packQty,
      stockQty: res.stockQty,
      minStockQty: res.minStockQty,
      costPrice: res.costPrice,
      salePrice: res.salePrice,
      packSalePrice: res.packSalePrice,
      isMarked: res.isMarked,
      unit: res.unit,
      trackStock: res.trackStock,
      baseStockQty: res.baseStockQty,
      minQty: res.minQty,
      maxQty: res.maxQty,
    );
  }

  Future<void> _openProductForm({
    Product? existing,
    String? initialBarcode,
  }) async {
    final res = await showModalBottomSheet<ProductFormResult>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => ProductFormSheet(
        existing: existing,
        initialBarcode: initialBarcode,
        findByBarcode: widget.controller.findExistingByBarcode,
        onSaveAndContinue: existing == null ? _saveProductResult : null,
        showTrackStock: widget.controller.isCafeMode,
      ),
    );
    if (!mounted || res == null) return;
    try {
      final saved = await _saveProductResult(res);
      if (mounted) {
        final onlineNote = widget.controller.isOnline
            ? "va POS'ga yuborildi ✓"
            : "(oflayn saqlandi — POS'ga avto-ketadi)";
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.kassaEmerald,
            content: Text('${saved.name} saqlandi $onlineNote'),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.danger,
            content: Text(e.toString().replaceFirst('Exception: ', '')),
          ),
        );
      }
    }
  }

  Future<void> _openIntake(Product product) async {
    final res = await showModalBottomSheet<QuickIntakeResult>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => QuickIntakeSheet(
        product: product,
        recentSuppliers: widget.controller.recentSuppliers,
      ),
    );
    if (!mounted || res == null) return;
    try {
      await widget.controller.recordQuickIntake(
        product: product,
        supplierName: res.supplierName,
        packsQty: res.packsQty,
        unitsQty: res.unitsQty,
        enteredAsPackCost: res.enteredAsPackCost,
        enteredPrice: res.enteredPrice,
        paidUzs: res.paidUzs,
        expiryDate: res.expiryDate,
      );
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.kassaEmerald,
            content: Text(
              '${product.name} ga kirim saqlandi ✓ '
              '(${widget.controller.isOnline ? "POS'ga yuborildi" : "oflayn, POS'ga avto-ketadi"})',
            ),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.danger,
            content: Text(e.toString().replaceFirst('Exception: ', '')),
          ),
        );
      }
    }
  }

  Future<void> _openWriteoff(Product product) async {
    final res = await showModalBottomSheet<WriteoffResult>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => WriteoffSheet(product: product),
    );
    if (!mounted || res == null) return;
    try {
      await widget.controller.recordWriteoff(
        product: product,
        qtyBase: res.qtyBase,
        reason: res.reason,
      );
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.omborOrange,
            content: Text(
              'Spisaniye: ${product.name} (-${product.formatQty(res.qtyBase)})',
            ),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            backgroundColor: BariBizColors.danger,
            content: Text(e.toString().replaceFirst('Exception: ', '')),
          ),
        );
      }
    }
  }
}
