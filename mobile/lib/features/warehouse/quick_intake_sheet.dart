import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../core/utils/qty_math.dart';
import '../../core/utils/supplier_memory.dart';
import '../../core/widgets/qty_stepper.dart';
import '../../models/product.dart';

class QuickIntakeResult {
  const QuickIntakeResult({
    required this.supplierName,
    required this.packsQty,
    required this.unitsQty,
    required this.enteredAsPackCost,
    required this.enteredPrice,
    required this.paidUzs,
    this.expiryDate,
  });

  /// Optional `YYYY-MM-DD` expiry of this delivery.
  final String? expiryDate;

  final String supplierName;
  final int packsQty;
  final int unitsQty;
  final bool enteredAsPackCost;
  final int enteredPrice;
  final int paidUzs;
}

/// Exact 2-Way Blok / Dona Cost Price Warehouse Intake sheet (100% parity with Desktop POS Kirim).
class QuickIntakeSheet extends StatefulWidget {
  const QuickIntakeSheet({
    super.key,
    required this.product,
    this.recentSuppliers = const [],
  });

  final Product product;

  /// Suppliers used before, most recent first: the first one is preselected, all are offered as chips.
  final List<String> recentSuppliers;

  @override
  State<QuickIntakeSheet> createState() => _QuickIntakeSheetState();
}

class _QuickIntakeSheetState extends State<QuickIntakeSheet> {
  late final _supplierCtrl = TextEditingController(
    text: initialSupplier(widget.recentSuppliers),
  );
  final _expiryCtrl = TextEditingController();
  late final _packsCtrl = TextEditingController(
    text: widget.product.isWeighed ? '0' : '1',
  );
  late final _unitsCtrl = TextEditingController(
    text: widget.product.isWeighed ? '' : '0',
  );
  late final TextEditingController _priceCtrl;
  late final TextEditingController _paidCtrl;
  bool _priceByPack = true;
  bool _paidTouched = false;
  String? _errorMsg;

  bool get _weighed => widget.product.isWeighed;

  /// Measured: the units field holds decimal text; the sheet result carries integer thousandths in `unitsQty`.
  int get _unitsValue =>
      _weighed ? (parseKgToGrams(_unitsCtrl.text) ?? 0) : _units;

  /// Digits only, never negative; garbage input counts as 0 (the form blocks saving a zero quantity).
  static int _nonNegative(String raw) {
    final v = int.tryParse(raw.trim()) ?? 0;
    return v < 0 ? 0 : v;
  }

  int get _pq => _weighed ? 1 : widget.product.effectivePackQty;
  int get _packs => _nonNegative(_packsCtrl.text);
  int get _units => _nonNegative(_unitsCtrl.text);
  int get _totalUnits => _weighed ? _unitsValue : _packs * _pq + _units;
  int get _enteredPrice => _nonNegative(_priceCtrl.text);

  // Exact Blok Kirim math matching Desktop POS SQLite to the single so'm!
  int get _unitCost =>
      _priceByPack ? ((_enteredPrice + (_pq ~/ 2)) ~/ _pq) : _enteredPrice;
  int get _totalCost => _weighed
      ? weighedValueUzs(_enteredPrice, _totalUnits)
      : (_priceByPack
            ? (_packs * _enteredPrice + _units * _unitCost)
            : (_enteredPrice * _totalUnits));
  int get _paid => _nonNegative(_paidCtrl.text);
  int get _debt => (_totalCost - _paid).clamp(0, _totalCost);

  @override
  void initState() {
    super.initState();
    _priceByPack = _pq > 1;
    final initialPrice = _priceByPack
        ? widget.product.effectivePackCostPrice
        : widget.product.costPrice;
    _priceCtrl = TextEditingController(text: initialPrice.toString());
    _paidCtrl = TextEditingController(text: initialPrice.toString());
  }

  @override
  void dispose() {
    _supplierCtrl.dispose();
    _expiryCtrl.dispose();
    _packsCtrl.dispose();
    _unitsCtrl.dispose();
    _priceCtrl.dispose();
    _paidCtrl.dispose();
    super.dispose();
  }

  void _recalc() {
    setState(() {
      _errorMsg = null;
      if (!_paidTouched) {
        _paidCtrl.text = _totalCost.toString();
      }
    });
  }

  /// Stepper change: loose dona beyond a full blok are folded into blok (same total, exact pack price).
  void _setQty({int? packs, int? units}) {
    final f = foldPacks(packs ?? _packs, units ?? _units, _pq);
    _packsCtrl.text = '${f.packs}';
    _unitsCtrl.text = '${f.units}';
    _recalc();
  }

  void _submit() {
    if (_totalUnits <= 0) {
      setState(() => _errorMsg = "Kirim miqdori 0 dan katta bo'lishi kerak");
      return;
    }
    if (_weighed &&
        (_totalUnits > kMaxWeighedGrams ||
            widget.product.stockQty + _totalUnits > kMaxWeighedGrams)) {
      setState(() => _errorMsg = weighedLimitMessage(widget.product.unit));
      return;
    }
    final expiryText = _expiryCtrl.text.trim();
    final expiry = expiryText.isEmpty ? null : parseExpiryDate(expiryText);
    if (expiryText.isNotEmpty && expiry == null) {
      setState(
        () => _errorMsg =
            "Yaroqlilik muddati YYYY-OO-KK ko'rinishida bo'lishi kerak (masalan 2027-03-15)",
      );
      return;
    }
    if (_paid > _totalCost) {
      setState(
        () => _errorMsg =
            "To'langan summa jami kirim summasidan (${formatUzs(_totalCost)} so'm) katta bo'lishi mumkin emas!",
      );
      return;
    }
    Navigator.of(context).pop(
      QuickIntakeResult(
        supplierName: _supplierCtrl.text,
        packsQty: _packs,
        unitsQty: _unitsValue,
        enteredAsPackCost: _priceByPack,
        enteredPrice: _enteredPrice,
        paidUzs: _paid,
        expiryDate: expiry,
      ),
    );
  }

  Future<void> _pickExpiry() async {
    final now = DateTime.now();
    final picked = await showDatePicker(
      context: context,
      initialDate: DateTime.tryParse(_expiryCtrl.text.trim()) ?? now,
      firstDate: DateTime(now.year - 1),
      lastDate: DateTime(now.year + 15),
    );
    if (picked == null || !mounted) return;
    String two(int v) => v.toString().padLeft(2, '0');
    setState(() {
      _expiryCtrl.text = '${picked.year}-${two(picked.month)}-${two(picked.day)}';
      _errorMsg = null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.product;
    final digitsOnly = [
      FilteringTextInputFormatter.digitsOnly,
      LengthLimitingTextInputFormatter(11),
    ];

    return Padding(
      padding: EdgeInsets.only(
        left: 16,
        right: 16,
        top: 12,
        bottom: MediaQuery.of(context).viewInsets.bottom + 20,
      ),
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Center(
              child: Container(
                width: 44,
                height: 4,
                margin: const EdgeInsets.only(bottom: 12),
                decoration: BoxDecoration(
                  color: Theme.of(context).dividerColor,
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
            ),
            Text(
              'Kirim (+): ${p.name}',
              style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w800),
            ),
            Text(
              'Joriy qoldiq: ${p.stockDetailLabel}',
              style: TextStyle(
                fontSize: 12,
                color: Theme.of(context).colorScheme.onSurfaceVariant,
              ),
            ),
            if (_errorMsg != null) ...[
              const SizedBox(height: 8),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 8,
                ),
                decoration: BoxDecoration(
                  color: BariBizColors.danger.withValues(alpha: 0.12),
                  borderRadius: BorderRadius.circular(10),
                  border: Border.all(
                    color: BariBizColors.danger.withValues(alpha: 0.4),
                  ),
                ),
                child: Text(
                  _errorMsg!,
                  style: const TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: BariBizColors.danger,
                  ),
                ),
              ),
            ],
            const SizedBox(height: 12),
            TextField(
              controller: _supplierCtrl,
              decoration: const InputDecoration(
                labelText: "Ta'minotchi nomi",
                prefixIcon: Icon(Icons.local_shipping_outlined),
              ),
            ),
            if (widget.recentSuppliers.isNotEmpty) ...[
              const SizedBox(height: 6),
              Wrap(
                spacing: 8,
                children: [
                  for (final name in widget.recentSuppliers)
                    ActionChip(
                      key: Key('supplier-chip-$name'),
                      label: Text(name),
                      onPressed: () =>
                          setState(() => _supplierCtrl.text = name),
                    ),
                ],
              ),
            ],
            const SizedBox(height: 10),
            TextField(
              key: const Key('intake_expiry'),
              controller: _expiryCtrl,
              keyboardType: TextInputType.datetime,
              inputFormatters: [
                FilteringTextInputFormatter.allow(RegExp(r'[0-9-]')),
                LengthLimitingTextInputFormatter(10),
              ],
              decoration: InputDecoration(
                labelText: 'Yaroqlilik muddati (ixtiyoriy)',
                hintText: 'YYYY-OO-KK',
                prefixIcon: const Icon(Icons.event_busy_outlined),
                suffixIcon: IconButton(
                  tooltip: 'Sanani tanlash',
                  icon: const Icon(Icons.calendar_month_outlined),
                  onPressed: _pickExpiry,
                ),
              ),
              onChanged: (_) {
                if (_errorMsg != null) setState(() => _errorMsg = null);
              },
            ),
            const SizedBox(height: 10),
            if (_weighed)
              TextField(
                controller: _unitsCtrl,
                keyboardType: const TextInputType.numberWithOptions(
                  decimal: true,
                ),
                inputFormatters: [
                  FilteringTextInputFormatter.allow(RegExp(r'[0-9.,]')),
                  LengthLimitingTextInputFormatter(13),
                ],
                decoration: InputDecoration(
                  labelText: 'Miqdor (${widget.product.unit})',
                ),
                onChanged: (_) => _recalc(),
              )
            else ...[
              if (_pq > 1) ...[
                QtyStepper(
                  keyPrefix: 'intake-packs',
                  label: 'Blok (1 bl = $_pq ta)',
                  value: _packs,
                  chips: blokChips(),
                  onChanged: (v) => _setQty(packs: v),
                ),
                const SizedBox(height: 10),
              ],
              QtyStepper(
                keyPrefix: 'intake-units',
                label: _pq > 1 ? "Qo'shimcha dona" : 'Dona',
                value: _units,
                chips: donaChips(_pq),
                onChanged: (v) => _setQty(units: v),
              ),
            ],
            if (_pq > 1 && !_weighed) ...[
              const SizedBox(height: 10),
              SegmentedButton<bool>(
                segments: const [
                  ButtonSegment(value: true, label: Text('1 Blok narxi')),
                  ButtonSegment(value: false, label: Text('1 Dona narxi')),
                ],
                selected: {_priceByPack},
                onSelectionChanged: (s) {
                  final next = s.first;
                  setState(() {
                    _priceByPack = next;
                    final suggested = next
                        ? widget.product.effectivePackCostPrice
                        : widget.product.costPrice;
                    _priceCtrl.text = suggested.toString();
                    if (!_paidTouched) {
                      _paidCtrl.text = _totalCost.toString();
                    }
                  });
                },
              ),
            ],
            const SizedBox(height: 10),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _priceCtrl,
                    keyboardType: TextInputType.number,
                    inputFormatters: digitsOnly,
                    decoration: InputDecoration(
                      labelText: _weighed
                          ? '1 ${widget.product.unit} kelish narxi'
                          : (_priceByPack
                                ? '1 Blok kelish narxi'
                                : '1 Dona kelish narxi'),
                    ),
                    onChanged: (_) => _recalc(),
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: TextField(
                    controller: _paidCtrl,
                    keyboardType: TextInputType.number,
                    inputFormatters: digitsOnly,
                    decoration: const InputDecoration(
                      labelText: "To'landi (so'm)",
                    ),
                    onChanged: (_) => setState(() {
                      _paidTouched = true;
                      _errorMsg = null;
                    }),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(
                  child: OutlinedButton(
                    style: OutlinedButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(10),
                      ),
                    ),
                    onPressed: () => setState(() {
                      _paidTouched = false;
                      _paidCtrl.text = _totalCost.toString();
                      _errorMsg = null;
                    }),
                    child: const Text(
                      "To'liq to'landi",
                      style: TextStyle(
                        fontSize: 11.5,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: OutlinedButton(
                    style: OutlinedButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(10),
                      ),
                    ),
                    onPressed: () => setState(() {
                      _paidTouched = true;
                      _paidCtrl.text = '0';
                      _errorMsg = null;
                    }),
                    child: const Text(
                      'Qarzga (0 so\'m)',
                      style: TextStyle(
                        fontSize: 11.5,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: BariBizColors.omborOrange.withValues(alpha: 0.12),
                borderRadius: BorderRadius.circular(12),
                border: Border.all(color: BariBizColors.omborOrange),
              ),
              child: Column(
                children: [
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      const Text('Jami kirim:'),
                      Text(
                        _weighed
                            ? formatMeasured(_totalUnits, widget.product.unit)
                            : '$_totalUnits dona (${formatStockPacks(_totalUnits, _pq)})',
                        style: const TextStyle(fontWeight: FontWeight.w800),
                      ),
                    ],
                  ),
                  const SizedBox(height: 4),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      Text(
                        _weighed
                            ? '1 ${widget.product.unit} kelish narxi:'
                            : '1 dona kelish narxi:',
                      ),
                      Text(
                        "${formatUzs(_unitCost)} so'm",
                        style: const TextStyle(fontWeight: FontWeight.w800),
                      ),
                    ],
                  ),
                  const SizedBox(height: 4),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      const Text(
                        'JAMI SUMMA:',
                        style: TextStyle(fontWeight: FontWeight.w800),
                      ),
                      Text(
                        "${formatUzs(_totalCost)} so'm",
                        style: const TextStyle(
                          fontSize: 15,
                          fontWeight: FontWeight.w800,
                          color: BariBizColors.omborOrange,
                        ),
                      ),
                    ],
                  ),
                  if (_debt > 0) ...[
                    const SizedBox(height: 4),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        const Text("Ta'minotchiga qarz:"),
                        Text(
                          "${formatUzs(_debt)} so'm",
                          style: const TextStyle(
                            fontWeight: FontWeight.w800,
                            color: BariBizColors.danger,
                          ),
                        ),
                      ],
                    ),
                  ],
                ],
              ),
            ),
            const SizedBox(height: 14),
            FilledButton.icon(
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(50),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(14),
                ),
              ),
              onPressed: _totalUnits <= 0 ? null : _submit,
              icon: const Icon(Icons.add_box_outlined),
              label: const Text(
                'KIRIMNI SAQLASH',
                style: TextStyle(fontWeight: FontWeight.w800),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
