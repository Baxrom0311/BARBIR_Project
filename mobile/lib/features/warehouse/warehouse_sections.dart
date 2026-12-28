// ignore_for_file: invalid_use_of_protected_member
part of 'warehouse_screen.dart';

/// Sections of the warehouse screen body (moved out of warehouse_screen.dart, no behaviour change).
extension WarehouseSections on WarehouseScreenState {
  Widget _buildValuationHeader(BuildContext context, AppController c) {
    // One line: the sync dot (tap = sync now), the stock value and the "Yangi" button. The status text
    // appears only when there is something to say (offline, queued, rejected, re-pair).
    final quiet =
        c.isOnline &&
        c.outbox.isEmpty &&
        c.failedEvents.isEmpty &&
        !c.needsRepair &&
        c.lastFailure == null;
    return Padding(
      padding: const EdgeInsets.fromLTRB(14, 8, 14, 6),
      child: Container(
        padding: const EdgeInsets.fromLTRB(12, 6, 8, 6),
        decoration: BoxDecoration(
          color: BariBizColors.obsidian,
          borderRadius: BorderRadius.circular(14),
        ),
        child: Column(
          children: [
            Row(
              children: [
                InkWell(
                  key: const Key('sync-dot'),
                  borderRadius: BorderRadius.circular(12),
                  onTap: () => c.syncAll(),
                  child: Padding(
                    padding: const EdgeInsets.all(8),
                    child: Container(
                      width: 10,
                      height: 10,
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: c.isOnline
                            ? BariBizColors.kassaEmerald
                            : BariBizColors.omborOrange,
                      ),
                    ),
                  ),
                ),
                Expanded(
                  child: Text(
                    "Ombor qiymati: ${formatUzs(c.warehouseCostValue)} so'm",
                    key: const Key('valuation-line'),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: Colors.white,
                      fontSize: 14,
                      fontWeight: FontWeight.w800,
                      fontFeatures: [FontFeature.tabularFigures()],
                    ),
                  ),
                ),
                const SizedBox(width: 6),
                FilledButton.icon(
                  style: FilledButton.styleFrom(
                    backgroundColor: BariBizColors.omborOrange,
                    foregroundColor: Colors.white,
                    minimumSize: const Size(0, 40),
                    padding: const EdgeInsets.symmetric(horizontal: 12),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                  ),
                  onPressed: () => _openProductForm(),
                  icon: const Icon(Icons.add_rounded, size: 18),
                  label: const Text(
                    'Yangi',
                    style: TextStyle(fontSize: 13, fontWeight: FontWeight.w800),
                  ),
                ),
              ],
            ),
            if (!quiet)
              Padding(
                padding: const EdgeInsets.fromLTRB(8, 0, 4, 4),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: Text(
                    c.connectionStatusLine,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: Color(0xFFCBD5E1),
                      fontSize: 11,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _buildSectionSwitcher(
    BuildContext context,
    AppController c,
    int allCount,
  ) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(14, 0, 14, 8),
      child: Row(
        children: [
          Expanded(
            child: BariFilterPill(
              label: 'Tovarlar ($allCount)',
              selected: _section == 0,
              activeColor: BariBizColors.obsidian,
              onTap: () => setState(() => _section = 0),
            ),
          ),
          const SizedBox(width: 8),
          Expanded(
            child: BariFilterPill(
              label: 'Harakatlar (${c.movements.length})',
              selected: _section == 1,
              activeColor: BariBizColors.obsidian,
              onTap: () => setState(() => _section = 1),
            ),
          ),
        ],
      ),
    );
  }

  List<Widget> _buildProductsSection(
    BuildContext context,
    AppController c,
    List<Product> filtered,
    int allCount,
    int lowCount,
    int outCount,
    int expiringCount,
  ) {
    return [
      // Search Bar
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: 14),
        child: TextField(
          controller: _searchCtrl,
          decoration: InputDecoration(
            hintText: 'Tovar nomi, kategoriya yoki shtrix-kod...',
            prefixIcon: const Icon(Icons.search_rounded, size: 20),
            suffixIcon: _query.isNotEmpty
                ? IconButton(
                    icon: const Icon(Icons.close_rounded, size: 18),
                    onPressed: () {
                      _searchCtrl.clear();
                      setState(() => _query = '');
                    },
                  )
                : null,
            isDense: true,
          ),
          onChanged: (v) => setState(() => _query = v),
        ),
      ),
      const SizedBox(height: 8),

      // Compact Filter Pills
      SizedBox(
        height: 34,
        child: ListView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: 14),
          children: [
            BariFilterPill(
              label: 'Barchasi ($allCount)',
              selected: _filter == _StockFilter.all,
              activeColor: BariBizColors.omborOrange,
              onTap: () => setState(() => _filter = _StockFilter.all),
            ),
            const SizedBox(width: 8),
            BariFilterPill(
              label: 'Kam ($lowCount)',
              selected: _filter == _StockFilter.low,
              activeColor: BariBizColors.obsidian,
              onTap: () => setState(() => _filter = _StockFilter.low),
            ),
            const SizedBox(width: 8),
            BariFilterPill(
              label: 'Tugagan ($outCount)',
              selected: _filter == _StockFilter.out,
              activeColor: BariBizColors.danger,
              onTap: () => setState(() => _filter = _StockFilter.out),
            ),
            const SizedBox(width: 8),
            BariFilterPill(
              key: const Key('filter_expiring'),
              label: 'Muddati yaqin ($expiringCount)',
              selected: _filter == _StockFilter.expiring,
              activeColor: BariBizColors.omborOrange,
              onTap: () => setState(() => _filter = _StockFilter.expiring),
            ),
          ],
        ),
      ),
      const SizedBox(height: 8),

      // Product Cards
      Expanded(
        child: RefreshIndicator(
          color: BariBizColors.omborOrange,
          onRefresh: () => c.syncAll(),
          child: filtered.isEmpty
              ? ListView(
                  padding: const EdgeInsets.all(24),
                  children: [
                    const SizedBox(height: 24),
                    const Icon(
                      Icons.inventory_2_outlined,
                      size: 46,
                      color: Color(0xFF94A3B8),
                    ),
                    const SizedBox(height: 10),
                    Text(
                      c.products.isEmpty
                          ? "Omborda hali mahsulotlar yo'q"
                          : 'Mos tovar topilmadi',
                      textAlign: TextAlign.center,
                      style: const TextStyle(
                        fontSize: 15.5,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      c.products.isEmpty
                          ? "Yangi mahsulot qo'shing yoki kompyuterdagi POS QR-kodini skanerlab ulang."
                          : "Boshqa so'z bilan qidiring yoki yangi tovar qo'shing.",
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        fontSize: 12.5,
                        color: Theme.of(context).colorScheme.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(height: 16),
                    Center(
                      child: Wrap(
                        spacing: 10,
                        runSpacing: 10,
                        alignment: WrapAlignment.center,
                        children: [
                          FilledButton.icon(
                            style: FilledButton.styleFrom(
                              backgroundColor: BariBizColors.omborOrange,
                              foregroundColor: Colors.white,
                            ),
                            onPressed: () => _openProductForm(),
                            icon: const Icon(Icons.add_rounded),
                            label: const Text("Yangi mahsulot qo'shish"),
                          ),
                          if (c.products.isEmpty)
                            OutlinedButton.icon(
                              style: OutlinedButton.styleFrom(
                                foregroundColor: BariBizColors.kassaEmerald,
                                side: const BorderSide(
                                  color: BariBizColors.kassaEmerald,
                                ),
                              ),
                              onPressed: () => openQrPairingFlow(context, c),
                              icon: const Icon(Icons.qr_code_2_rounded),
                              label: const Text("POS'ga ulash (QR)"),
                            ),
                        ],
                      ),
                    ),
                  ],
                )
              : ListView.separated(
                  padding: const EdgeInsets.fromLTRB(14, 2, 14, 20),
                  itemCount: filtered.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 8),
                  itemBuilder: (context, idx) {
                    final p = filtered[idx];
                    final stockColor = p.isOutOfStock
                        ? BariBizColors.danger
                        : (p.isLowStock
                              ? BariBizColors.omborOrange
                              : BariBizColors.kassaEmerald);

                    return Card(
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(14),
                        side: BorderSide(color: Theme.of(context).dividerColor),
                      ),
                      child: InkWell(
                        borderRadius: BorderRadius.circular(14),
                        onTap: () => _openProductActions(p),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 14,
                            vertical: 11,
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Row(
                                children: [
                                  Expanded(
                                    child: Text(
                                      p.name,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: const TextStyle(
                                        fontSize: 14.5,
                                        fontWeight: FontWeight.w800,
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 8),
                                  // Cafe dish: no stock to show.
                                  p.isDish
                                      ? const BariPill(
                                          key: Key('dish_badge'),
                                          text: 'Taom',
                                          color: BariBizColors.kassaEmerald,
                                          fontSize: 11,
                                        )
                                      : BariPill(
                                          text: p.stockLabel,
                                          color: stockColor,
                                          fontSize: 11,
                                        ),
                                ],
                              ),
                              const SizedBox(height: 2),
                              if (p.expiryLabel() != null) ...[
                                Padding(
                                  padding: const EdgeInsets.only(bottom: 3),
                                  child: Align(
                                    alignment: Alignment.centerLeft,
                                    child: BariPill(
                                      key: const Key('expiry_badge'),
                                      text: p.expiryLabel()!,
                                      color: (p.daysToExpiry() ?? 0) < 0
                                          ? BariBizColors.danger
                                          : BariBizColors.omborOrange,
                                      fontSize: 10.5,
                                    ),
                                  ),
                                ),
                              ],
                              Text(
                                '${p.category} • ${p.codeLine}',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 11,
                                  color: Theme.of(context)
                                      .colorScheme
                                      .onSurfaceVariant,
                                ),
                              ),
                              const SizedBox(height: 7),
                              Row(
                                children: [
                                  Expanded(
                                    child: Text(
                                      "${formatUzs(p.costPrice)} → ${formatUzs(p.salePrice)} ${p.priceUnit}",
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontSize: 12.5,
                                        fontWeight: FontWeight.w700,
                                        color: Theme.of(context)
                                            .colorScheme
                                            .onSurfaceVariant,
                                        fontFeatures: const [
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 4),
                                  OutlinedButton(
                                    key: Key('card-price-${p.id}'),
                                    style: OutlinedButton.styleFrom(
                                      tapTargetSize:
                                          MaterialTapTargetSize.shrinkWrap,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 12,
                                        vertical: 6,
                                      ),
                                      minimumSize: const Size(0, 40),
                                      shape: RoundedRectangleBorder(
                                        borderRadius: BorderRadius.circular(9),
                                      ),
                                    ),
                                    onPressed: () => _openQuickPrice(p),
                                    child: const Text(
                                      'Narx',
                                      style: TextStyle(
                                        fontSize: 12,
                                        fontWeight: FontWeight.w800,
                                      ),
                                    ),
                                  ),
                                  if (!p.isDish) ...[
                                  const SizedBox(width: 6),
                                  FilledButton(
                                    style: FilledButton.styleFrom(
                                      backgroundColor:
                                          BariBizColors.omborOrange,
                                      foregroundColor: Colors.white,
                                      tapTargetSize:
                                          MaterialTapTargetSize.shrinkWrap,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 12,
                                        vertical: 6,
                                      ),
                                      minimumSize: const Size(0, 40),
                                      shape: RoundedRectangleBorder(
                                        borderRadius: BorderRadius.circular(9),
                                      ),
                                    ),
                                    onPressed: () => _openIntake(p),
                                    child: const Text(
                                      '+ Kirim',
                                      style: TextStyle(
                                        fontSize: 12,
                                        fontWeight: FontWeight.w800,
                                      ),
                                    ),
                                  ),
                                  ],
                                ],
                              ),
                            ],
                          ),
                        ),
                      ),
                    );
                  },
                ),
        ),
      ),
    ];
  }

  List<Widget> _buildMovementsSection(BuildContext context, AppController c) {
    return [
      // Warehouse Movements Ledger (Yangi tovar, Kirim, Spisaniye, Inventarizatsiya)
      Expanded(
        child: RefreshIndicator(
          color: BariBizColors.omborOrange,
          onRefresh: () => c.syncAll(),
          child: c.movements.isEmpty
              ? ListView(
                  padding: const EdgeInsets.all(24),
                  children: [
                    const SizedBox(height: 28),
                    const Icon(
                      Icons.swap_vert_rounded,
                      size: 46,
                      color: Color(0xFF94A3B8),
                    ),
                    const SizedBox(height: 10),
                    const Text(
                      'Ombor harakatlari hali yo\'q',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        fontSize: 15,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      'Yangi mahsulot qo\'shing, kirim yoki spisaniye qiling — barcha harakatlar bu yerda ko\'rinadi va POS bilan sinxronlanadi.',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        fontSize: 12.5,
                        color: Theme.of(context).colorScheme.onSurfaceVariant,
                      ),
                    ),
                  ],
                )
              : ListView.separated(
                  padding: const EdgeInsets.fromLTRB(14, 2, 14, 20),
                  itemCount: c.movements.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 8),
                  itemBuilder: (context, idx) =>
                      _MovementTile(movement: c.movements[idx]),
                ),
        ),
      ),
    ];
  }
}
