import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../../core/state/app_controller.dart';
import '../../../core/theme/app_theme.dart';
import '../../../core/utils/formatters.dart';
import '../../../core/utils/intake_math.dart';
import '../../../models/product.dart';
import '../../../models/receipt_draft.dart';

String _fmtQty(double? q) {
  if (q == null) return '?';
  if (q == q.roundToDouble()) return q.round().toString();
  return q
      .toStringAsFixed(3)
      .replaceFirst(RegExp(r'0+$'), '')
      .replaceAll('.', ',');
}

/// Step 2: review and fix the AI draft, then approve it as ordinary intakes.
class ReceiptReviewScreen extends StatefulWidget {
  const ReceiptReviewScreen({
    super.key,
    required this.controller,
    required this.draft,
  });

  final AppController controller;
  final ReceiptDraft draft;

  @override
  State<ReceiptReviewScreen> createState() => _ReceiptReviewScreenState();
}

class _ReceiptReviewScreenState extends State<ReceiptReviewScreen> {
  late final TextEditingController _supplier = TextEditingController(
    text: widget.draft.supplier,
  );
  late final TextEditingController _date = TextEditingController(
    text: widget.draft.date,
  );
  // One id per review session: approving twice yields the same intake ids (no double booking).
  final String _receiptId = generateUniqueId('in');
  bool _approving = false;
  bool _done = false;

  ReceiptDraft get d => widget.draft;

  @override
  void dispose() {
    _supplier.dispose();
    _date.dispose();
    super.dispose();
  }

  Future<void> _pickProduct(ReceiptLine l) async {
    final p = await showModalBottomSheet<Product>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (_) => _ProductPicker(
        products: stockTrackedProducts(widget.controller.products),
        suggestions: l.matches,
        initialQuery: l.product == null ? l.name : '',
      ),
    );
    if (p == null || !mounted) return;
    setState(() {
      l.product = p;
      final m = l.matches.where((m) => m.productId == p.id);
      l.matchScore = m.isEmpty ? null : m.first.score;
    });
  }

  Future<void> _edit(ReceiptLine l) async {
    final name = TextEditingController(text: l.name);
    final qty = TextEditingController(
      text: l.qty == null ? '' : _fmtQty(l.qty),
    );
    final price = TextEditingController(text: l.unitPrice?.toString() ?? '');
    var unit = l.unit;
    const units = ['dona', 'kg', 'litr', 'metr', 'blok', 'boshqa'];
    if (!units.contains(unit)) unit = 'boshqa';
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setS) => AlertDialog(
          title: const Text('Qatorni tahrirlash'),
          content: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextField(
                  controller: name,
                  decoration: const InputDecoration(labelText: 'Nomi'),
                ),
                TextField(
                  controller: qty,
                  keyboardType: const TextInputType.numberWithOptions(
                    decimal: true,
                  ),
                  decoration: const InputDecoration(labelText: 'Miqdor'),
                ),
                DropdownButtonFormField<String>(
                  initialValue: unit,
                  decoration: const InputDecoration(labelText: 'Birlik'),
                  items: [
                    for (final u in units)
                      DropdownMenuItem(value: u, child: Text(u)),
                  ],
                  onChanged: (v) => setS(() => unit = v ?? unit),
                ),
                TextField(
                  controller: price,
                  keyboardType: TextInputType.number,
                  inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                  decoration: const InputDecoration(
                    labelText: "Narx (so'm, 1 birlik uchun)",
                  ),
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Bekor qilish'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Saqlash'),
            ),
          ],
        ),
      ),
    );
    final n = name.text, q = qty.text, p = price.text;
    name.dispose();
    qty.dispose();
    price.dispose();
    if (ok != true || !mounted) return;
    setState(() {
      l.name = n.trim().isEmpty ? l.name : n.trim();
      l.qty = double.tryParse(q.trim().replaceAll(',', '.'));
      l.unit = unit;
      l.unitPrice = int.tryParse(p.trim());
      l.recomputeTotal();
    });
  }

  int? _previewCost() {
    var sum = 0;
    for (final it in d.buildIntakes(_receiptId)) {
      sum += calcIntake(
        product: it.product,
        packsQty: it.packsQty,
        unitsQty: it.unitsQty,
        enteredAsPackCost: it.enteredAsPackCost,
        enteredPrice: it.enteredPrice,
        paidUzs: 0,
      ).totalCost;
    }
    return sum;
  }

  Future<void> _approve() async {
    if (_approving || _done || !d.canApprove) return;
    setState(() => _approving = true); // double-tap guard, set before any await
    try {
      final int? cost;
      try {
        cost = _previewCost();
      } catch (e) {
        _error(e.toString().replaceFirst('Exception: ', ''));
        return;
      }
      final supplier = _supplier.text.trim().isEmpty
          ? "Umumiy ta'minotchi"
          : _supplier.text.trim();
      final go = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Kirimni tasdiqlaysizmi?'),
          content: Text(
            "Ta'minotchi: $supplier\n"
            'Qatorlar: ${d.included.length} ta'
            '${d.lines.length > d.included.length ? ' (${d.lines.length - d.included.length} ta o\'tkazib yuborildi)' : ''}\n'
            "Kirim summasi: ${formatUzs(cost ?? 0)} so'm\n\n"
            "Ombor qoldig'i oshadi va to'liq to'langan deb yoziladi.",
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Orqaga'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Kirim qilish'),
            ),
          ],
        ),
      );
      if (go != true || !mounted) return;
      d.supplier = _supplier.text.trim();
      d.date = _date.text.trim();
      await widget.controller.recordReceiptIntake(
        lines: d.buildIntakes(_receiptId),
        supplierName: supplier,
        notes: d.notes,
      );
      _done = true;
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          backgroundColor: BariBizColors.kassaEmerald,
          content: Text('Chekdan kirim saqlandi ✓'),
        ),
      );
      Navigator.of(context).pop(true);
    } catch (e) {
      _error(e.toString().replaceFirst('Exception: ', ''));
    } finally {
      if (mounted) setState(() => _approving = false);
    }
  }

  void _error(String m) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(backgroundColor: BariBizColors.danger, content: Text(m)),
    );
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final mismatch = d.sumMismatch;
    return Scaffold(
      appBar: AppBar(
        title: const Text(
          'Chekni tekshirish',
          style: TextStyle(fontWeight: FontWeight.w900),
        ),
      ),
      body: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 10, 14, 4),
            child: Row(
              children: [
                Expanded(
                  flex: 3,
                  child: TextField(
                    controller: _supplier,
                    decoration: const InputDecoration(
                      labelText: "Ta'minotchi",
                      isDense: true,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  flex: 2,
                  child: TextField(
                    controller: _date,
                    decoration: const InputDecoration(
                      labelText: 'Sana (YYYY-OO-KK)',
                      isDense: true,
                    ),
                  ),
                ),
              ],
            ),
          ),
          if (d.warnings.isNotEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 4),
              child: Text(
                d.warnings.join('\n'),
                style: const TextStyle(
                  fontSize: 12,
                  color: BariBizColors.warning,
                ),
              ),
            ),
          Expanded(
            child: d.lines.isEmpty
                ? const Center(child: Text("Chekdan qator topilmadi"))
                : ListView.builder(
                    padding: const EdgeInsets.fromLTRB(14, 4, 14, 8),
                    itemCount: d.lines.length,
                    itemBuilder: (_, i) => _lineCard(d.lines[i], cs),
                  ),
          ),
          _footer(mismatch, cs),
        ],
      ),
    );
  }

  Widget _lineCard(ReceiptLine l, ColorScheme cs) {
    final issues = l.skipped ? <String>[] : l.issues;
    final yellow = issues.isNotEmpty;
    return Opacity(
      opacity: l.skipped ? 0.5 : 1,
      child: Card(
        key: Key('line_${l.idx}'),
        color: yellow ? BariBizColors.warning.withValues(alpha: 0.16) : null,
        margin: const EdgeInsets.only(bottom: 8),
        child: Padding(
          padding: const EdgeInsets.all(10),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      l.name,
                      style: const TextStyle(
                        fontWeight: FontWeight.w800,
                        fontSize: 14,
                      ),
                    ),
                  ),
                  Text(
                    '${formatUzs(l.effectiveTotal)} so\'m',
                    style: const TextStyle(fontWeight: FontWeight.w800),
                  ),
                ],
              ),
              Text(
                '${_fmtQty(l.qty)} ${l.unit} × '
                '${l.unitPrice == null ? '?' : formatUzs(l.unitPrice!)}',
                style: TextStyle(fontSize: 12.5, color: cs.onSurfaceVariant),
              ),
              InkWell(
                onTap: l.skipped ? null : () => _pickProduct(l),
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 6),
                  child: Row(
                    children: [
                      Icon(
                        l.product == null
                            ? Icons.link_off_rounded
                            : Icons.link_rounded,
                        size: 16,
                      ),
                      const SizedBox(width: 6),
                      Expanded(
                        child: Text(
                          l.product == null
                              ? 'Mahsulot tanlang'
                              : '${l.product!.name}'
                                    '${l.matchScore == null ? '' : ' (${(l.matchScore! * 100).round()}%)'}',
                          style: const TextStyle(fontWeight: FontWeight.w700),
                        ),
                      ),
                      const Icon(Icons.edit_outlined, size: 14),
                    ],
                  ),
                ),
              ),
              if (yellow)
                Text(
                  issues.join(' • '),
                  style: const TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: Color(0xFFB45309),
                  ),
                ),
              if (l.product == null && !l.skipped)
                const Text(
                  "Yangi mahsulotni avval Ombor'da qo'shing",
                  style: TextStyle(fontSize: 11.5),
                ),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    onPressed: () => setState(() => l.skipped = !l.skipped),
                    child: Text(l.skipped ? "Qo'shish" : "O'tkazib yuborish"),
                  ),
                  IconButton(
                    tooltip: 'Tahrirlash',
                    onPressed: () => _edit(l),
                    icon: const Icon(Icons.edit_note_rounded),
                  ),
                  IconButton(
                    tooltip: "O'chirish",
                    onPressed: () => setState(() => d.lines.remove(l)),
                    icon: const Icon(Icons.delete_outline_rounded),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _footer(bool mismatch, ColorScheme cs) {
    final blocking = d.blockingCount;
    final diff = d.sumDifference;
    return Material(
      elevation: 8,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 10, 14, 14),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _row("Tanlangan qatorlar yig'indisi", d.includedSum),
            _row('Chek jami', d.total),
            if (d.discount != 0) _row('Chegirma', d.discount),
            if (mismatch)
              Container(
                key: const Key('sum_mismatch'),
                margin: const EdgeInsets.only(top: 6),
                padding: const EdgeInsets.all(8),
                decoration: BoxDecoration(
                  color: BariBizColors.danger,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(
                  "Summalar mos emas: farq ${formatSignedUzs(diff ?? 0)} so'm",
                  style: const TextStyle(
                    color: Colors.white,
                    fontWeight: FontWeight.w800,
                  ),
                ),
              ),
            if (blocking > 0)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  "$blocking ta qatorni to'ldiring yoki o'tkazib yuboring",
                  style: const TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: BariBizColors.danger,
                  ),
                ),
              ),
            const SizedBox(height: 8),
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.kassaEmerald,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(50),
              ),
              onPressed: d.canApprove && !_approving ? _approve : null,
              child: const Text(
                'TASDIQLASH VA KIRIM QILISH',
                style: TextStyle(fontWeight: FontWeight.w900),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _row(String label, int? v) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 1),
    child: Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: [
        Text(label, style: const TextStyle(fontSize: 13)),
        Text(
          v == null ? '-' : "${formatUzs(v)} so'm",
          style: const TextStyle(fontWeight: FontWeight.w800),
        ),
      ],
    ),
  );
}

class _ProductPicker extends StatefulWidget {
  const _ProductPicker({
    required this.products,
    required this.suggestions,
    required this.initialQuery,
  });

  final List<Product> products;
  final List<ReceiptMatch> suggestions;
  final String initialQuery;

  @override
  State<_ProductPicker> createState() => _ProductPickerState();
}

class _ProductPickerState extends State<_ProductPicker> {
  late final _ctrl = TextEditingController();
  String _q = '';

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final byId = {for (final p in widget.products) p.id: p};
    final sugg = [
      for (final m in widget.suggestions)
        if (_q.isEmpty && byId[m.productId] != null) byId[m.productId]!,
    ];
    final found = [
      for (final p in widget.products)
        if (_q.trim().isNotEmpty && p.matchesQuery(_q)) p,
    ].take(50).toList();
    final list = _q.trim().isEmpty ? sugg : found;
    return Padding(
      padding: EdgeInsets.only(
        bottom: MediaQuery.of(context).viewInsets.bottom,
        left: 14,
        right: 14,
        top: 12,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          TextField(
            controller: _ctrl,
            autofocus: true,
            decoration: InputDecoration(
              hintText: "Nom, shtrix-kod yoki SKU bo'yicha qidiring",
              prefixIcon: const Icon(Icons.search_rounded),
              helperText: widget.initialQuery.isEmpty
                  ? null
                  : 'Chekda: ${widget.initialQuery}',
            ),
            onChanged: (v) => setState(() => _q = v),
          ),
          Flexible(
            child: list.isEmpty
                ? const Padding(
                    padding: EdgeInsets.all(20),
                    child: Text('Mahsulot topilmadi'),
                  )
                : ListView(
                    shrinkWrap: true,
                    children: [
                      for (final p in list)
                        ListTile(
                          title: Text(p.name),
                          subtitle: Text(p.codeLine),
                          onTap: () => Navigator.pop(context, p),
                        ),
                    ],
                  ),
          ),
        ],
      ),
    );
  }
}
