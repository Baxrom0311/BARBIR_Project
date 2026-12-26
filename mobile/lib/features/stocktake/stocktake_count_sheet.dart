import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../core/utils/qty_math.dart';
import '../../core/widgets/qty_stepper.dart';
import '../../models/stocktake.dart';

typedef StocktakeEntry = ({int packs, int units});

/// Blok + Dona entry. In add mode the result is added to [alreadyCounted];
/// in edit mode ([isEdit]) it replaces it. Returns null when dismissed.
Future<StocktakeEntry?> showStocktakeCountSheet(
  BuildContext context, {
  required String productName,
  required int packQty,
  int? alreadyCounted,
  int initialPacks = 0,
  int initialUnits = 0,
  bool isEdit = false,
  bool isWeighed = false,
  String unit = 'kg',
}) {
  return showModalBottomSheet<StocktakeEntry>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (_) => _CountSheet(
      productName: productName,
      packQty: packQty < 1 ? 1 : packQty,
      alreadyCounted: alreadyCounted,
      initialPacks: initialPacks,
      initialUnits: initialUnits,
      isEdit: isEdit,
      isWeighed: isWeighed,
      unit: unit,
    ),
  );
}

class _CountSheet extends StatefulWidget {
  const _CountSheet({
    required this.productName,
    required this.packQty,
    required this.alreadyCounted,
    required this.initialPacks,
    required this.initialUnits,
    required this.isEdit,
    required this.isWeighed,
    required this.unit,
  });

  final String productName;
  final int packQty;
  final int? alreadyCounted;
  final int initialPacks;
  final int initialUnits;
  final bool isEdit;

  /// Weighed product: one kg field; the entry carries grams in `units` (and 0 `packs`).
  final bool isWeighed;

  /// `kg`, `litr` or `metr` (only used when [isWeighed]).
  final String unit;

  @override
  State<_CountSheet> createState() => _CountSheetState();
}

class _CountSheetState extends State<_CountSheet> {
  // Weighed products keep a decimal text field; Blok / Dona use steppers (no system keyboard).
  late final _units = TextEditingController(
    text: widget.isWeighed
        ? (widget.initialUnits > 0
              ? formatKgNumber(widget.initialUnits)
              : (widget.isEdit ? '0' : ''))
        : '',
  );
  late int _packsN = widget.packQty > 1 ? widget.initialPacks : 0;
  late int _unitsN = widget.initialUnits;

  /// The user changed a quantity (so an explicit zero may be saved).
  bool _touched = false;

  @override
  void dispose() {
    _units.dispose();
    super.dispose();
  }

  void _setQty({int? packs, int? units}) {
    final f = foldPacks(
      packs ?? _packsN,
      units ?? _unitsN,
      widget.packQty > 1 ? widget.packQty : 1,
    );
    setState(() {
      _touched = true;
      _packsN = f.packs;
      _unitsN = f.units;
    });
  }

  int get _packValue => widget.packQty > 1 ? _packsN : 0;
  int get _unitValue =>
      widget.isWeighed ? (parseKgToGrams(_units.text) ?? 0) : _unitsN;
  int get _total => stocktakeTotalUnits(
    packs: _packValue,
    units: _unitValue,
    packQty: widget.packQty,
  );

  // Zero is a valid count ("none on the shelf"), but only when typed explicitly.
  bool get _tooHeavy => widget.isWeighed && _total > kMaxWeighedGrams;

  bool get _canSave {
    if (_tooHeavy) return false;
    if (_total > 0) return true;
    if (widget.isWeighed && parseKgToGrams(_units.text) == null) return false;
    final typed = widget.isWeighed
        ? _units.text.isNotEmpty
        : (_touched || widget.isEdit);
    return typed && (widget.isEdit || widget.alreadyCounted == null);
  }

  void _save() {
    if (!_canSave) return;
    Navigator.of(context).pop((packs: _packValue, units: _unitValue));
  }

  Widget _weighedField() {
    return Expanded(
      child: TextField(
        key: const Key('stocktake-units'),
        controller: _units,
        keyboardType: const TextInputType.numberWithOptions(decimal: true),
        inputFormatters: [
          FilteringTextInputFormatter.allow(RegExp(r'[0-9.,]')),
          LengthLimitingTextInputFormatter(13),
        ],
        style: const TextStyle(fontSize: 22, fontWeight: FontWeight.w900),
        decoration: InputDecoration(labelText: 'Miqdor (${widget.unit})'),
        onChanged: (_) => setState(() {}),
        onSubmitted: (_) => _save(),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final before = widget.alreadyCounted;
    return Padding(
      padding: EdgeInsets.fromLTRB(
        16,
        18,
        16,
        18 + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              widget.productName,
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w900),
            ),
            const SizedBox(height: 4),
            Text(
              widget.isWeighed
                  ? (widget.isEdit
                        ? 'Sanalgan miqdorni tuzatish (${widget.unit})'
                        : before == null
                        ? "O'lchanadigan tovar: ${widget.unit} da kiriting (masalan 12,5)"
                        : 'Oldin sanalgan: ${formatMeasured(before, widget.unit)} — yangisi qo\'shiladi')
                  : widget.isEdit
                  ? 'Sanalgan miqdorni tuzatish (1 blok = ${widget.packQty} dona)'
                  : before == null
                  ? '1 blok = ${widget.packQty} dona'
                  : 'Oldin sanalgan: ${formatStockPacks(before, widget.packQty)} — yangisi qo\'shiladi',
              style: TextStyle(
                fontSize: 12.5,
                color: Theme.of(context).colorScheme.onSurfaceVariant,
              ),
            ),
            const SizedBox(height: 14),
            if (widget.isWeighed)
              Row(children: [_weighedField()])
            else ...[
              if (widget.packQty > 1) ...[
                QtyStepper(
                  keyPrefix: 'stocktake-packs',
                  label: 'Blok (1 blok = ${widget.packQty} dona)',
                  value: _packsN,
                  chips: blokChips(),
                  onChanged: (v) => _setQty(packs: v),
                ),
                const SizedBox(height: 12),
              ],
              QtyStepper(
                keyPrefix: 'stocktake-units',
                label: 'Dona',
                value: _unitsN,
                chips: donaChips(widget.packQty),
                onChanged: (v) => _setQty(units: v),
              ),
            ],
            const SizedBox(height: 12),
            Text(
              widget.isWeighed
                  ? 'Jami: ${formatMeasured(_total, widget.unit)}'
                  : 'Jami: $_total dona',
              textAlign: TextAlign.center,
              style: const TextStyle(
                fontSize: 18,
                fontWeight: FontWeight.w900,
                fontFeatures: [FontFeature.tabularFigures()],
              ),
            ),
            if (_tooHeavy) ...[
              const SizedBox(height: 8),
              Text(
                weighedLimitMessage(widget.unit),
                key: Key('stocktake-weight-error'),
                textAlign: TextAlign.center,
                style: TextStyle(
                  color: BariBizColors.danger,
                  fontWeight: FontWeight.w700,
                  fontSize: 12.5,
                ),
              ),
            ],
            const SizedBox(height: 12),
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(50),
              ),
              onPressed: _canSave ? _save : null,
              child: Text(widget.isEdit ? 'SAQLASH' : "QO'SHISH"),
            ),
          ],
        ),
      ),
    );
  }
}
