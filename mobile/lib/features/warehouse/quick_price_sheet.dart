import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../core/utils/qty_math.dart';
import '../../models/product.dart';

class QuickPriceResult {
  const QuickPriceResult({required this.salePrice, this.packSalePrice});
  final int salePrice;
  final int? packSalePrice;
}

/// Why [sale] / [pack] are not acceptable for [p] (null = fine). Same rules as the full product form.
String? quickPriceError(Product p, int sale, int pack) {
  if (sale <= 0) return 'Sotuv narxini kiriting (0 dan katta)';
  if (p.costPrice > 0 && sale < p.costPrice) {
    return "Sotuv narxi kelish narxidan kam bo'lishi mumkin emas!";
  }
  final pq = p.effectivePackQty;
  if (!p.isWeighed &&
      pq > 1 &&
      pack > 0 &&
      p.costPrice > 0 &&
      pack < p.costPrice * pq) {
    return "Blok sotuv narxi blok kelish narxidan kam bo'lishi mumkin emas!";
  }
  return null;
}

/// Two-field price sheet (sale price, pack price) with the live margin: the quick way to fix a price
/// without opening the 15-field product form.
class QuickPriceSheet extends StatefulWidget {
  const QuickPriceSheet({super.key, required this.product});

  final Product product;

  @override
  State<QuickPriceSheet> createState() => _QuickPriceSheetState();
}

class _QuickPriceSheetState extends State<QuickPriceSheet> {
  late final TextEditingController _saleCtrl = TextEditingController(
    text: '${widget.product.salePrice}',
  );
  late final TextEditingController _packCtrl = TextEditingController(
    text: widget.product.packSalePrice == null
        ? ''
        : '${widget.product.packSalePrice}',
  );
  String? _error;

  Product get _p => widget.product;
  bool get _hasPack => !_p.isWeighed && _p.effectivePackQty > 1;

  int get _sale => int.tryParse(_saleCtrl.text.trim()) ?? 0;
  int get _pack => int.tryParse(_packCtrl.text.trim()) ?? 0;

  @override
  void dispose() {
    _saleCtrl.dispose();
    _packCtrl.dispose();
    super.dispose();
  }

  String _marginText(int sale, int cost) {
    final m = marginPercent(sale, cost);
    if (m == null) return "Kelish narxi yo'q";
    final s = m.toStringAsFixed(1).replaceAll('.', ',');
    return 'Ustama: ${m >= 0 ? '+' : ''}$s%';
  }

  void _save() {
    final err = quickPriceError(_p, _sale, _hasPack ? _pack : 0);
    if (err != null) {
      setState(() => _error = err);
      return;
    }
    Navigator.of(context).pop(
      QuickPriceResult(
        salePrice: _sale,
        packSalePrice: _hasPack && _pack > 0 ? _pack : null,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = _p;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final digits = [
      FilteringTextInputFormatter.digitsOnly,
      LengthLimitingTextInputFormatter(11),
    ];
    return Padding(
      padding: EdgeInsets.fromLTRB(
        16,
        14,
        16,
        18 + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              p.name,
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w900),
            ),
            const SizedBox(height: 2),
            Text(
              "Kelish narxi: ${formatUzs(p.costPrice)} ${p.priceUnit}",
              style: TextStyle(fontSize: 12, color: muted),
            ),
            if (_error != null) ...[
              const SizedBox(height: 8),
              Text(
                _error!,
                key: const Key('price-error'),
                style: const TextStyle(
                  color: BariBizColors.danger,
                  fontWeight: FontWeight.w700,
                  fontSize: 12.5,
                ),
              ),
            ],
            const SizedBox(height: 12),
            TextField(
              key: const Key('price-sale'),
              controller: _saleCtrl,
              keyboardType: TextInputType.number,
              inputFormatters: digits,
              style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w900),
              decoration: InputDecoration(
                labelText: p.isWeighed
                    ? "Sotuv narxi (1 ${p.unit})"
                    : 'Sotuv narxi (1 dona)',
              ),
              onChanged: (_) => setState(() => _error = null),
            ),
            const SizedBox(height: 4),
            Text(
              _marginText(_sale, p.costPrice),
              key: const Key('price-margin'),
              style: TextStyle(fontSize: 12.5, fontWeight: FontWeight.w700, color: muted),
            ),
            if (_hasPack) ...[
              const SizedBox(height: 12),
              TextField(
                key: const Key('price-pack'),
                controller: _packCtrl,
                keyboardType: TextInputType.number,
                inputFormatters: digits,
                style: const TextStyle(
                  fontSize: 20,
                  fontWeight: FontWeight.w900,
                ),
                decoration: InputDecoration(
                  labelText: 'Blok sotuv narxi (1 bl = ${p.effectivePackQty} ta)',
                  hintText: "Bo'sh = dona narxi x ${p.effectivePackQty}",
                ),
                onChanged: (_) => setState(() => _error = null),
              ),
              const SizedBox(height: 4),
              Text(
                _pack > 0
                    ? _marginText(_pack, p.costPrice * p.effectivePackQty)
                    : '',
                key: const Key('price-pack-margin'),
                style: TextStyle(fontSize: 12.5, fontWeight: FontWeight.w700, color: muted),
              ),
            ],
            const SizedBox(height: 14),
            FilledButton(
              key: const Key('price-save'),
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(50),
              ),
              onPressed: _save,
              child: const Text(
                'NARXNI SAQLASH',
                style: TextStyle(fontWeight: FontWeight.w900),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
