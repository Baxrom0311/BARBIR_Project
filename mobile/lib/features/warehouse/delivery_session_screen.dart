import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/delivery_session.dart';
import '../../core/utils/formatters.dart';
import '../../core/utils/qty_math.dart';
import '../../core/utils/supplier_memory.dart';
import '../../models/product.dart';
import '../inventory/barcode_scanner_screen.dart';

/// One delivery (kirim) session: the supplier is chosen once, scanned or searched products pile up as
/// lines with a running total, and ONE confirm books everything (one `stock_intake` per line).
class DeliverySessionScreen extends StatefulWidget {
  const DeliverySessionScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<DeliverySessionScreen> createState() => _DeliverySessionScreenState();
}

class _DeliverySessionScreenState extends State<DeliverySessionScreen> {
  final DeliverySession _session = DeliverySession();
  late final TextEditingController _supplierCtrl = TextEditingController(
    text: initialSupplier(_c.recentSuppliers),
  );
  final TextEditingController _searchCtrl = TextEditingController();
  bool _paidInFull = true;
  bool _busy = false;

  AppController get _c => widget.controller;

  @override
  void dispose() {
    _supplierCtrl.dispose();
    _searchCtrl.dispose();
    super.dispose();
  }

  void _toast(String text, Color color) {
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text), backgroundColor: color));
  }

  /// Adds one blok (or one dona for a product without a pack) of [p]; same product again adds on.
  ScanFeedback _addProduct(Product p) {
    if (p.isDish) {
      // Cafe dish: sold without stock, nothing to receive.
      return ScanFeedback("${p.name}: taom (qoldiqsiz), kirim qilinmaydi", ok: false);
    }
    if (p.isWeighed) {
      return ScanFeedback(
        "${p.name}: o'lchanadigan tovar, Ombor ro'yxatidan alohida kirim qiling",
        ok: false,
      );
    }
    final pq = p.effectivePackQty;
    final byPack = pq > 1;
    final line = DeliveryLine(
      intakeId: generateUniqueId('in'),
      product: p,
      packs: byPack ? 1 : 0,
      units: byPack ? 0 : 1,
      enteredAsPackCost: byPack,
      enteredPrice: byPack ? p.effectivePackCostPrice : p.costPrice,
    );
    if (mounted) setState(() => _session.add(line));
    return ScanFeedback(
      '${p.name}  +1 ${byPack ? 'blok' : 'dona'}',
      onUndo: () {
        if (mounted) {
          setState(
            () => _session.subtract(p.id, packs: line.packs, units: line.units),
          );
        }
      },
    );
  }

  ScanFeedback? _onScanned(String code) {
    final found = _c.findProductByScannedCode(code);
    if (found == null) {
      final parsed = parseScannerCode(code);
      final clean = parsed.barcode.isNotEmpty ? parsed.barcode : code.trim();
      return ScanFeedback(
        "Yangi shtrix-kod ($clean): avval Ombor > Yangi bilan qo'shing",
        ok: false,
      );
    }
    return _addProduct(found.product);
  }

  Future<void> _scan() async {
    await Navigator.of(context).push<void>(
      MaterialPageRoute(
        builder: (_) => BarcodeScannerScreen(
          title: 'Kirim — skaner',
          doneLabel: 'TAYYOR',
          onScan: _onScanned,
        ),
      ),
    );
    if (mounted) setState(() {});
  }

  void _addFromSearch(Product p) {
    final fb = _addProduct(p);
    if (!fb.ok) _toast(fb.message, BariBizColors.danger);
    _searchCtrl.clear();
    setState(() {});
  }

  void _bump(DeliveryLine l, int delta) {
    final byPack = l.product.effectivePackQty > 1;
    final cur = byPack ? l.packs : l.units;
    final next = stepQty(cur, delta);
    setState(() {
      if (next <= 0 && (byPack ? l.units : l.packs) <= 0) {
        _session.remove(l.intakeId);
      } else {
        _session.replace(
          byPack ? l.copyWith(packs: next) : l.copyWith(units: next),
        );
      }
    });
  }

  Future<void> _editPrice(DeliveryLine l) async {
    final ctrl = TextEditingController(text: '${l.enteredPrice}');
    final v = await showDialog<int>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(
          l.enteredAsPackCost ? '1 blok kelish narxi' : '1 dona kelish narxi',
        ),
        content: TextField(
          key: const Key('delivery-price-input'),
          controller: ctrl,
          autofocus: true,
          keyboardType: TextInputType.number,
          inputFormatters: [
            FilteringTextInputFormatter.digitsOnly,
            LengthLimitingTextInputFormatter(11),
          ],
          onSubmitted: (t) => Navigator.of(ctx).pop(int.tryParse(t)),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Bekor'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(int.tryParse(ctrl.text)),
            child: const Text('OK'),
          ),
        ],
      ),
    );
    ctrl.dispose();
    if (v == null || !mounted) return;
    setState(() => _session.replace(l.copyWith(enteredPrice: v)));
  }

  Future<void> _confirm() async {
    if (_session.isEmpty || _busy) return;
    final messenger = ScaffoldMessenger.of(context);
    final navigator = Navigator.of(context);
    setState(() => _busy = true);
    try {
      final n = await _c.recordDeliverySession(
        lines: _session.lines,
        supplierName: _supplierCtrl.text,
        paidInFull: _paidInFull,
      );
      final note = _c.isOnline
          ? "POS'ga yuborildi"
          : "oflayn saqlandi, POS'ga avto-ketadi";
      messenger.showSnackBar(
        SnackBar(
          backgroundColor: BariBizColors.kassaEmerald,
          content: Text('Kirim saqlandi: $n ta tovar ($note)'),
        ),
      );
      if (mounted) navigator.pop(true);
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

  Future<bool> _confirmLeave() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Kirimni bekor qilish'),
        content: Text(
          "${_session.lines.length} ta qator saqlanmagan. Chiqsangiz hammasi o'chadi.",
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Qolish'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('Chiqish'),
          ),
        ],
      ),
    );
    return ok == true;
  }

  String _qtyText(DeliveryLine l) {
    final pq = l.product.effectivePackQty;
    if (pq <= 1) return '${l.units} dona';
    return l.units > 0 ? '${l.packs} blok + ${l.units} dona' : '${l.packs} blok';
  }

  Widget _lineTile(DeliveryLine l) {
    final p = l.product;
    final byPack = p.effectivePackQty > 1;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final id = p.id;
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 8, 6, 8),
        child: Row(
          children: [
            Expanded(
              child: InkWell(
                key: Key('line-price-$id'),
                onTap: () => _editPrice(l),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      p.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 14.5,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                    Text(
                      '${_qtyText(l)} • ${formatUzs(l.enteredPrice)} / '
                      '${l.enteredAsPackCost ? 'blok' : 'dona'}',
                      style: TextStyle(fontSize: 11.5, color: muted),
                    ),
                    Text(
                      "${formatUzs(l.totalCost)} so'm",
                      style: const TextStyle(
                        fontSize: 13,
                        fontWeight: FontWeight.w800,
                        color: BariBizColors.omborOrange,
                        fontFeatures: [FontFeature.tabularFigures()],
                      ),
                    ),
                  ],
                ),
              ),
            ),
            IconButton(
              key: Key('line-minus-$id'),
              tooltip: byPack ? '-1 blok' : '-1 dona',
              icon: const Icon(Icons.remove_circle_outline_rounded),
              iconSize: 30,
              onPressed: () => _bump(l, -1),
            ),
            IconButton(
              key: Key('line-plus-$id'),
              tooltip: byPack ? '+1 blok' : '+1 dona',
              icon: const Icon(Icons.add_circle_rounded),
              iconSize: 30,
              color: BariBizColors.omborOrange,
              onPressed: () => _bump(l, 1),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final query = _searchCtrl.text.trim();
    final matches = query.isEmpty
        ? const <Product>[]
        : _c.products
              .where((p) => p.isActive && p.trackStock && p.matchesQuery(query))
              .take(8)
              .toList();
    final lines = _session.lines;
    return PopScope<Object?>(
      canPop: _session.isEmpty,
      onPopInvokedWithResult: (didPop, _) async {
        if (didPop) return;
        final navigator = Navigator.of(context);
        if (await _confirmLeave() && mounted) navigator.pop();
      },
      child: Scaffold(
        appBar: AppBar(
          title: const Text(
            'Kirim sessiyasi',
            style: TextStyle(fontSize: 18, fontWeight: FontWeight.w900),
          ),
        ),
        body: Column(
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 10, 14, 0),
              child: TextField(
                key: const Key('delivery-supplier'),
                controller: _supplierCtrl,
                decoration: const InputDecoration(
                  labelText: "Ta'minotchi",
                  prefixIcon: Icon(Icons.local_shipping_outlined),
                  isDense: true,
                ),
              ),
            ),
            if (_c.recentSuppliers.isNotEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(14, 6, 14, 0),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: Wrap(
                    spacing: 8,
                    children: [
                      for (final name in _c.recentSuppliers)
                        ActionChip(
                          key: Key('supplier-chip-$name'),
                          label: Text(name),
                          onPressed: () =>
                              setState(() => _supplierCtrl.text = name),
                        ),
                    ],
                  ),
                ),
              ),
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 8, 14, 8),
              child: TextField(
                key: const Key('delivery-search'),
                controller: _searchCtrl,
                decoration: const InputDecoration(
                  hintText: 'Tovar nomi yoki shtrix-kod',
                  prefixIcon: Icon(Icons.search_rounded),
                  isDense: true,
                ),
                onChanged: (_) => setState(() {}),
                onSubmitted: (v) {
                  final found = _c.findProductByScannedCode(v);
                  if (found != null) _addFromSearch(found.product);
                },
              ),
            ),
            Expanded(
              child: query.isNotEmpty
                  ? ListView(
                      children: [
                        if (matches.isEmpty)
                          const Padding(
                            padding: EdgeInsets.all(24),
                            child: Center(child: Text('Tovar topilmadi')),
                          ),
                        for (final p in matches)
                          ListTile(
                            key: Key('delivery-match-${p.id}'),
                            title: Text(p.name),
                            subtitle: Text(p.codeLine),
                            trailing: const Icon(
                              Icons.add_circle_outline_rounded,
                            ),
                            onTap: () => _addFromSearch(p),
                          ),
                      ],
                    )
                  : lines.isEmpty
                  ? const Center(
                      child: Padding(
                        padding: EdgeInsets.all(24),
                        child: Text(
                          "Tovarlarni skanerlang yoki qidiring. Har bir skaner 1 blok qo'shadi.",
                          textAlign: TextAlign.center,
                        ),
                      ),
                    )
                  : ListView.separated(
                      padding: const EdgeInsets.fromLTRB(14, 0, 14, 8),
                      itemCount: lines.length,
                      separatorBuilder: (_, _) => const SizedBox(height: 8),
                      itemBuilder: (_, i) => _lineTile(lines[i]),
                    ),
            ),
            SafeArea(
              top: false,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(14, 4, 14, 10),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            "Jami: ${formatUzs(_session.totalCost)} so'm • ${_session.totalBase} dona",
                            key: const Key('delivery-total'),
                            style: const TextStyle(
                              fontSize: 15,
                              fontWeight: FontWeight.w900,
                              fontFeatures: [FontFeature.tabularFigures()],
                            ),
                          ),
                        ),
                        const Text(
                          "To'liq to'landi",
                          style: TextStyle(fontSize: 12),
                        ),
                        Switch(
                          key: const Key('delivery-paid'),
                          value: _paidInFull,
                          onChanged: (v) => setState(() => _paidInFull = v),
                        ),
                      ],
                    ),
                    Row(
                      children: [
                        Expanded(
                          child: OutlinedButton.icon(
                            key: const Key('delivery-scan'),
                            style: OutlinedButton.styleFrom(
                              minimumSize: const Size.fromHeight(50),
                            ),
                            onPressed: _scan,
                            icon: const Icon(Icons.qr_code_scanner_rounded),
                            label: const Text('SKANER'),
                          ),
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          flex: 2,
                          child: FilledButton.icon(
                            key: const Key('delivery-confirm'),
                            style: FilledButton.styleFrom(
                              backgroundColor: BariBizColors.omborOrange,
                              foregroundColor: Colors.white,
                              minimumSize: const Size.fromHeight(50),
                            ),
                            onPressed: _session.isEmpty || _busy
                                ? null
                                : _confirm,
                            icon: const Icon(Icons.check_rounded),
                            label: Text(
                              'TASDIQLASH (${lines.length})',
                              style: const TextStyle(
                                fontWeight: FontWeight.w900,
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
