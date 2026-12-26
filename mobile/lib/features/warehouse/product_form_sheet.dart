import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../core/widgets/bari_components.dart';
import '../../models/product.dart';
import '../inventory/barcode_scanner_screen.dart';

class ProductFormResult {
  const ProductFormResult({
    this.id,
    required this.name,
    required this.barcode,
    this.packBarcode,
    required this.category,
    required this.packQty,
    required this.stockQty,
    required this.minStockQty,
    required this.costPrice,
    required this.salePrice,
    this.packSalePrice,
    required this.isMarked,
    this.unit = 'dona',
    this.trackStock,
    this.baseStockQty,
    this.minQty = 0,
    this.maxQty = 0,
  });

  /// Stock of the existing product when the form was opened (null for a new product). The stock edit is
  /// sent as a delta against it.
  final int? baseStockQty;

  final String? id;
  final String name;
  final String barcode;
  final String? packBarcode;
  final String category;
  final int packQty;
  final int stockQty;
  final int minStockQty;
  final int costPrice;
  final int salePrice;
  final int? packSalePrice;
  final bool isMarked;

  /// Reorder threshold and target stock in base units (0 = unset).
  final int minQty;
  final int maxQty;

  /// `dona`, `kg`, `litr` or `metr` (measured units keep stock in thousandths).
  final String unit;

  /// Cafe mode only: false = a dish sold without stock. Null when the switch was not shown (shops):
  /// then `track_stock` is not sent at all.
  final bool? trackStock;
}

/// Production-Grade Add / Edit Product Bottom Sheet:
/// - Camera barcode scanning for BOTH Dona and Blok barcodes + Auto-Barcode
/// - Instant duplicate-barcode detection & inline Uzbek validation
/// - Category quick presets + Smart Blok presets (1/6/12/20/24)
/// - 2-way Cost input (1 Dona vs 1 Blok) + Live Profit & Margin (%) indicator
/// - Initial Stock entry in Blok + Dona (live total dona calculation)
/// - Supports "SAQLASH + YANA" for rapid warehouse shelf onboarding
class ProductFormSheet extends StatefulWidget {
  const ProductFormSheet({
    super.key,
    this.existing,
    this.initialBarcode,
    this.findByBarcode,
    this.onSaveAndContinue,
    this.showTrackStock = false,
  });

  final Product? existing;
  final String? initialBarcode;
  final Product? Function(String barcode)? findByBarcode;
  final Future<Product> Function(ProductFormResult result)? onSaveAndContinue;

  /// Fast-food / cafe shops: show the "Qoldiqsiz (taom)" switch.
  final bool showTrackStock;

  @override
  State<ProductFormSheet> createState() => _ProductFormSheetState();
}

class _ProductFormSheetState extends State<ProductFormSheet> {
  static const _categories = [
    'Ichimliklar',
    'Suv',
    'Energetik',
    'Oziq-ovqat',
    'Shirinliklar',
    'Maishiy',
    "Qo'shimcha",
  ];

  late final TextEditingController _nameCtrl;
  late final TextEditingController _barcodeCtrl;
  late final TextEditingController _packBarcodeCtrl;
  late final TextEditingController _categoryCtrl;
  late final TextEditingController _stockPacksCtrl;
  late final TextEditingController _stockUnitsCtrl;
  late final TextEditingController _minStockCtrl;
  late final TextEditingController _minQtyCtrl;
  late final TextEditingController _maxQtyCtrl;
  late final TextEditingController _costCtrl;
  late final TextEditingController _saleCtrl;
  late final TextEditingController _packSaleCtrl;

  late int _packQty;
  late bool _isMarked;
  late String _unit;
  late bool _isDish;
  bool _costByPack = false;
  String? _errorMsg;
  String? _savedBanner;
  bool _saving = false;

  int _parseInt(String raw) {
    final digits = raw.replaceAll(RegExp(r'[^0-9]'), '');
    return int.tryParse(digits) ?? 0;
  }

  int get _effectiveUnitCost {
    final raw = _parseInt(_costCtrl.text);
    if (_costByPack && _packQty > 1) {
      return (raw + (_packQty ~/ 2)) ~/ _packQty;
    }
    return raw;
  }

  int get _salePrice => _parseInt(_saleCtrl.text);

  /// Measured unit (kg, litr, metr): thousandths, price per whole unit, no Blok.
  bool get _weighed => isMeasuredUnit(_unit);

  /// The unit of a product that has stock cannot change (its quantities would change scale).
  bool get _unitLocked =>
      widget.existing != null && widget.existing!.stockQty != 0;

  int get _totalStockUnits {
    // Measured stock is never edited here (only intake/writeoff/stocktake move it).
    if (_weighed) {
      final e = widget.existing;
      return e != null && e.isWeighed ? e.stockQty : 0;
    }
    final p = _packQty > 1 ? _parseInt(_stockPacksCtrl.text) : 0;
    final u = _parseInt(_stockUnitsCtrl.text);
    return p * _packQty + u;
  }

  Product? get _duplicateMatch {
    if (widget.existing != null || widget.findByBarcode == null) return null;
    final bc = _barcodeCtrl.text.trim();
    if (bc.isEmpty) return null;
    return widget.findByBarcode!(bc);
  }

  @override
  void initState() {
    super.initState();
    final p = widget.existing;
    _packQty = p?.effectivePackQty ?? 6;
    _isMarked = p?.isMarked ?? false;
    _unit = p?.unit ?? 'dona';
    _isDish = p?.isDish ?? false;

    _nameCtrl = TextEditingController(text: p?.name ?? '');
    _barcodeCtrl = TextEditingController(
      text: p?.barcode ?? widget.initialBarcode ?? '',
    );
    _packBarcodeCtrl = TextEditingController(text: p?.packBarcode ?? '');
    _categoryCtrl = TextEditingController(text: p?.category ?? 'Ichimliklar');

    final existingStock = p?.stockQty ?? 0;
    final initPacks = _packQty > 1 ? (existingStock ~/ _packQty) : 0;
    final initUnits = _packQty > 1 ? (existingStock % _packQty) : existingStock;
    _stockPacksCtrl = TextEditingController(
      text: p == null ? '' : (initPacks > 0 ? initPacks.toString() : ''),
    );
    _stockUnitsCtrl = TextEditingController(
      text: p == null ? '' : (initUnits > 0 ? initUnits.toString() : ''),
    );

    _minQtyCtrl = TextEditingController(
      text: (p?.minQty ?? 0) > 0 ? p!.minQty.toString() : '',
    );
    _maxQtyCtrl = TextEditingController(
      text: (p?.maxQty ?? 0) > 0 ? p!.maxQty.toString() : '',
    );
    _minStockCtrl = TextEditingController(
      text: p != null && p.isWeighed
          ? formatKgNumber(p.minStockQty)
          : (p?.minStockQty ?? 12).toString(),
    );
    _costCtrl = TextEditingController(
      text: (p?.costPrice ?? 0) > 0 ? p!.costPrice.toString() : '',
    );
    _saleCtrl = TextEditingController(
      text: (p?.salePrice ?? 0) > 0 ? p!.salePrice.toString() : '',
    );
    _packSaleCtrl = TextEditingController(
      text: (p?.packSalePrice ?? 0) > 0 ? p!.packSalePrice.toString() : '',
    );
  }

  @override
  void dispose() {
    _nameCtrl.dispose();
    _barcodeCtrl.dispose();
    _packBarcodeCtrl.dispose();
    _categoryCtrl.dispose();
    _stockPacksCtrl.dispose();
    _stockUnitsCtrl.dispose();
    _minStockCtrl.dispose();
    _minQtyCtrl.dispose();
    _maxQtyCtrl.dispose();
    _costCtrl.dispose();
    _saleCtrl.dispose();
    _packSaleCtrl.dispose();
    super.dispose();
  }

  void _autoBarcode() {
    final ts = DateTime.now().millisecondsSinceEpoch % 1000000000;
    setState(() {
      _barcodeCtrl.text = '200${ts.toString().padLeft(9, '0')}';
      _errorMsg = null;
    });
  }

  Future<void> _scanInto(TextEditingController ctrl, String title) async {
    FocusManager.instance.primaryFocus?.unfocus();
    final raw = await Navigator.of(context, rootNavigator: true).push<String>(
      MaterialPageRoute(builder: (_) => BarcodeScannerScreen(title: title)),
    );
    if (!mounted || raw == null || raw.trim().isEmpty) return;
    final parsed = parseScannerCode(raw);
    setState(() {
      ctrl.text = parsed.barcode.isNotEmpty ? parsed.barcode : raw.trim();
      if (parsed.markingCode != null) {
        _isMarked = true;
      }
      _errorMsg = null;
    });
  }

  ProductFormResult? _validateAndBuild() {
    final name = _nameCtrl.text.trim().replaceAll(RegExp(r'\s+'), ' ');
    if (name.length < 2) {
      setState(
        () => _errorMsg =
            "Mahsulot nomi kamida 2 ta belgidan iborat bo'lishi kerak",
      );
      return null;
    }
    final bc = _barcodeCtrl.text.trim();
    if (bc.isNotEmpty && (bc.length < 3 || bc.contains(RegExp(r'\s')))) {
      setState(
        () => _errorMsg =
            "Shtrix-kod kamida 3 ta belgi va bo'sh joysiz bo'lishi kerak",
      );
      return null;
    }
    final pbc = _packBarcodeCtrl.text.trim();
    if (pbc.isNotEmpty && bc.isNotEmpty && pbc == bc) {
      setState(
        () => _errorMsg = "Blok shtrix-kodi dona shtrix-kodi bilan bir xil bo'lishi mumkin emas",
      );
      return null;
    }
    if (_weighed &&
        (parseKgToGrams(_minStockCtrl.text) ?? 0) > kMaxWeighedGrams) {
      setState(() => _errorMsg = weighedLimitMessage(_unit));
      return null;
    }
    if (_weighed && parseKgToGrams(_minStockCtrl.text) == null) {
      setState(
        () => _errorMsg =
            "Min ogohlantirish $_unit da bo'lishi kerak (masalan 5 yoki 2,5)",
      );
      return null;
    }
    final sale = _salePrice;
    final cost = _effectiveUnitCost;
    if (sale <= 0) {
      setState(() => _errorMsg = 'Sotuv narxini kiriting (0 dan katta)');
      return null;
    }
    if (cost > 0 && sale < cost) {
      setState(
        () =>
            _errorMsg = "Sotuv narxi kelish narxidan kam bo'lishi mumkin emas!",
      );
      return null;
    }
    final ps = _parseInt(_packSaleCtrl.text);
    if (!_weighed && _packQty > 1 && ps > 0 && cost > 0 && ps < cost * _packQty) {
      setState(
        () => _errorMsg =
            "Blok sotuv narxi blok kelish narxidan kam bo'lishi mumkin emas!",
      );
      return null;
    }
    setState(() => _errorMsg = null);
    return ProductFormResult(
      id: widget.existing?.id,
      name: name,
      barcode: bc,
      packBarcode: _weighed ? '' : pbc,
      category: _categoryCtrl.text.trim().isEmpty
          ? 'Ichimliklar'
          : _categoryCtrl.text.trim(),
      packQty: _weighed ? 1 : _packQty,
      stockQty: _totalStockUnits,
      minStockQty: _weighed
          ? (parseKgToGrams(_minStockCtrl.text) ?? 0)
          : _parseInt(_minStockCtrl.text),
      costPrice: cost,
      salePrice: sale,
      packSalePrice: (!_weighed && _packQty > 1 && ps > 0) ? ps : null,
      isMarked: _isMarked,
      unit: _unit,
      trackStock: widget.showTrackStock ? !_isDish : null,
      baseStockQty: widget.existing?.stockQty,
      minQty: _weighed ? (widget.existing?.minQty ?? 0) : _parseInt(_minQtyCtrl.text),
      maxQty: _weighed ? (widget.existing?.maxQty ?? 0) : _parseInt(_maxQtyCtrl.text),
    );
  }

  Future<void> _handleSave({required bool addAnother}) async {
    if (_saving) return;
    final result = _validateAndBuild();
    if (result == null) return;

    if (!addAnother || widget.onSaveAndContinue == null) {
      Navigator.of(context).pop(result);
      return;
    }

    setState(() => _saving = true);
    try {
      final saved = await widget.onSaveAndContinue!(result);
      if (!mounted) return;
      setState(() {
        _saving = false;
        _savedBanner = '"${saved.name}" qo\'shildi va POS\'ga yuborildi ✓';
        _nameCtrl.clear();
        _barcodeCtrl.clear();
        _packBarcodeCtrl.clear();
        _stockPacksCtrl.clear();
        _stockUnitsCtrl.clear();
        _minQtyCtrl.clear();
        _maxQtyCtrl.clear();
        _costCtrl.clear();
        _saleCtrl.clear();
        _packSaleCtrl.clear();
        _isMarked = false;
        _errorMsg = null;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _saving = false;
        _errorMsg = e.toString().replaceFirst('Exception: ', '');
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final isEdit = widget.existing != null;
    final unitCost = _effectiveUnitCost;
    final sale = _salePrice;
    final profit = sale - unitCost;
    final marginPct = unitCost > 0 ? ((profit / unitCost) * 100) : 0.0;
    final suggestedPackSale = sale > 0 && _packQty > 1 ? sale * _packQty : 0;
    final dup = _duplicateMatch;

    return Padding(
      padding: EdgeInsets.only(
        left: 16,
        right: 16,
        top: 10,
        bottom: MediaQuery.of(context).viewInsets.bottom + 20,
      ),
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Center(
              child: Container(
                width: 38,
                height: 4,
                margin: const EdgeInsets.only(bottom: 10),
                decoration: BoxDecoration(
                  color: BariBizColors.lightBorder,
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
            ),
            Row(
              children: [
                Expanded(
                  child: Text(
                    isEdit ? 'Tovarni tahrirlash' : "Yangi mahsulot qo'shish",
                    style: const TextStyle(
                      fontSize: 18,
                      fontWeight: FontWeight.w900,
                    ),
                  ),
                ),
                IconButton(
                  visualDensity: VisualDensity.compact,
                  onPressed: () => Navigator.of(context).pop(),
                  icon: const Icon(Icons.close_rounded, size: 20),
                ),
              ],
            ),

            if (_savedBanner != null) ...[
              const SizedBox(height: 6),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 8,
                ),
                decoration: BoxDecoration(
                  color: BariBizColors.kassaEmerald.withValues(alpha: 0.14),
                  borderRadius: BorderRadius.circular(10),
                  border: Border.all(
                    color: BariBizColors.kassaEmerald.withValues(alpha: 0.4),
                  ),
                ),
                child: Text(
                  _savedBanner!,
                  style: const TextStyle(
                    fontSize: 12.5,
                    fontWeight: FontWeight.w700,
                    color: BariBizColors.kassaEmerald,
                  ),
                ),
              ),
            ],

            if (_errorMsg != null) ...[
              const SizedBox(height: 6),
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
                    fontSize: 12.5,
                    fontWeight: FontWeight.w700,
                    color: BariBizColors.danger,
                  ),
                ),
              ),
            ],

            const SizedBox(height: 10),
            TextField(
              controller: _nameCtrl,
              textCapitalization: TextCapitalization.sentences,
              decoration: const InputDecoration(
                labelText: 'Mahsulot nomi *',
                hintText: 'Masalan: Coca-Cola 1.5L',
                isDense: true,
              ),
              onChanged: (_) {
                if (_errorMsg != null) setState(() => _errorMsg = null);
              },
            ),
            const SizedBox(height: 10),

            // Dona barcode + Camera scan + Auto generator
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _barcodeCtrl,
                    decoration: const InputDecoration(
                      labelText: 'Dona shtrix-kodi',
                      hintText: 'Skanerlang yoki Avto bosing',
                      isDense: true,
                    ),
                    onChanged: (_) => setState(() {}),
                  ),
                ),
                const SizedBox(width: 6),
                IconButton.filled(
                  tooltip: 'Kamera bilan shtrix-kod urish',
                  style: IconButton.styleFrom(
                    backgroundColor: BariBizColors.omborOrange,
                    foregroundColor: Colors.white,
                    minimumSize: const Size(44, 44),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                  ),
                  onPressed: () =>
                      _scanInto(_barcodeCtrl, 'Dona shtrix-kodini skanerlang'),
                  icon: const Icon(Icons.qr_code_scanner_rounded, size: 20),
                ),
                const SizedBox(width: 6),
                OutlinedButton(
                  style: OutlinedButton.styleFrom(
                    minimumSize: const Size(52, 44),
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                  ),
                  onPressed: _autoBarcode,
                  child: const Text(
                    'Avto',
                    style: TextStyle(fontWeight: FontWeight.w700),
                  ),
                ),
              ],
            ),

            if (dup != null) ...[
              const SizedBox(height: 6),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 10,
                  vertical: 7,
                ),
                decoration: BoxDecoration(
                  color: BariBizColors.omborOrange.withValues(alpha: 0.12),
                  borderRadius: BorderRadius.circular(10),
                  border: Border.all(
                    color: BariBizColors.omborOrange.withValues(alpha: 0.4),
                  ),
                ),
                child: Text(
                  'Bu shtrix-kod mavjud: "${dup.name}" — saqlasangiz ushbu tovar yangilanadi.',
                  style: const TextStyle(
                    fontSize: 11.5,
                    fontWeight: FontWeight.w700,
                    color: BariBizColors.omborOrange,
                  ),
                ),
              ),
            ],

            const SizedBox(height: 10),

            // Category Quick Chips
            const Text(
              'Kategoriya:',
              style: TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 6),
            SizedBox(
              height: 32,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: _categories.length,
                separatorBuilder: (_, _) => const SizedBox(width: 6),
                itemBuilder: (_, idx) {
                  final cat = _categories[idx];
                  return BariFilterPill(
                    label: cat,
                    selected: _categoryCtrl.text.trim() == cat,
                    activeColor: BariBizColors.omborOrange,
                    onTap: () => setState(() => _categoryCtrl.text = cat),
                  );
                },
              ),
            ),
            const SizedBox(height: 12),

            // Unit selector (Dona / Kg / Litr / Metr)
            const Text(
              "O'lchov birligi:",
              style: TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 6),
            Wrap(
              key: const Key('unit_selector'),
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final u in kProductUnits)
                  BariFilterPill(
                    label: unitTitle(u),
                    selected: _unit == u,
                    activeColor: BariBizColors.omborOrange,
                    onTap: () {
                      if (_unitLocked && u != _unit) {
                        setState(
                          () => _errorMsg =
                              "Qoldig'i bor tovarning birligini o'zgartirib bo'lmaydi",
                        );
                        return;
                      }
                      setState(() {
                        _unit = u;
                        if (isMeasuredUnit(u)) _costByPack = false;
                        _errorMsg = null;
                      });
                    },
                  ),
              ],
            ),
            const SizedBox(height: 12),

            // Smart Blok Presets
            if (!_weighed) ...[
              const Text(
                'Qadoqlash (1 Blokdagi soni):',
                style: TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 6),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [1, 6, 12, 20, 24].map((pq) {
                  return BariFilterPill(
                    label: pq == 1 ? '1 dona' : '$pq ta/bl',
                    selected: _packQty == pq,
                    activeColor: BariBizColors.omborOrange,
                    onTap: () => setState(() {
                      _packQty = pq;
                      if (pq == 1) _costByPack = false;
                    }),
                  );
                }).toList(),
              ),
            ],

            if (!_weighed && _packQty > 1) ...[
              const SizedBox(height: 10),
              Row(
                children: [
                  Expanded(
                    child: TextField(
                      controller: _packBarcodeCtrl,
                      decoration: const InputDecoration(
                        labelText: 'Blok shtrix-kodi (ixtiyoriy)',
                        isDense: true,
                      ),
                    ),
                  ),
                  const SizedBox(width: 6),
                  IconButton.outlined(
                    tooltip: 'Blok shtrix-kodini skanerlash',
                    style: IconButton.styleFrom(
                      minimumSize: const Size(44, 44),
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(12),
                      ),
                    ),
                    onPressed: () => _scanInto(
                      _packBarcodeCtrl,
                      'Blok shtrix-kodini skanerlang',
                    ),
                    icon: const Icon(Icons.qr_code_scanner_rounded, size: 20),
                  ),
                ],
              ),
            ],

            const SizedBox(height: 12),

            // 2-Way Cost Toggle (only when packQty > 1)
            if (!_weighed && _packQty > 1) ...[
              Row(
                children: [
                  const Text(
                    'Kelish narxi turi:',
                    style: TextStyle(
                      fontSize: 11.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(width: 8),
                  BariFilterPill(
                    label: '1 dona',
                    selected: !_costByPack,
                    activeColor: BariBizColors.obsidian,
                    onTap: () => setState(() => _costByPack = false),
                  ),
                  const SizedBox(width: 6),
                  BariFilterPill(
                    label: '1 blok ($_packQty ta)',
                    selected: _costByPack,
                    activeColor: BariBizColors.obsidian,
                    onTap: () => setState(() => _costByPack = true),
                  ),
                ],
              ),
              const SizedBox(height: 8),
            ],

            // Prices Row
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _costCtrl,
                    keyboardType: TextInputType.number,
                    inputFormatters: [
                      FilteringTextInputFormatter.digitsOnly,
                      LengthLimitingTextInputFormatter(11),
                    ],
                    decoration: InputDecoration(
                      labelText: _weighed
                          ? 'Kelish (1 $_unit)'
                          : (_costByPack
                                ? 'Kelish (1 blok)'
                                : 'Kelish (1 dona)'),
                      isDense: true,
                    ),
                    onChanged: (_) => setState(() {}),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: TextField(
                    controller: _saleCtrl,
                    keyboardType: TextInputType.number,
                    inputFormatters: [
                      FilteringTextInputFormatter.digitsOnly,
                      LengthLimitingTextInputFormatter(11),
                    ],
                    decoration: InputDecoration(
                      labelText: _weighed
                          ? 'Sotuv (1 $_unit) *'
                          : 'Sotuv (1 dona) *',
                      isDense: true,
                    ),
                    onChanged: (_) => setState(() {}),
                  ),
                ),
                if (!_weighed && _packQty > 1) ...[
                  const SizedBox(width: 8),
                  Expanded(
                    child: TextField(
                      controller: _packSaleCtrl,
                      keyboardType: TextInputType.number,
                      inputFormatters: [
                        FilteringTextInputFormatter.digitsOnly,
                        LengthLimitingTextInputFormatter(11),
                      ],
                      decoration: InputDecoration(
                        labelText: 'Blok sotuv',
                        hintText: suggestedPackSale > 0
                            ? formatUzs(suggestedPackSale)
                            : null,
                        isDense: true,
                      ),
                    ),
                  ),
                ],
              ],
            ),

            // Live Profit & Margin Indicator
            if (sale > 0) ...[
              const SizedBox(height: 8),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 11,
                  vertical: 7,
                ),
                decoration: BoxDecoration(
                  color:
                      (profit >= 0
                              ? BariBizColors.kassaEmerald
                              : BariBizColors.danger)
                          .withValues(alpha: 0.10),
                  borderRadius: BorderRadius.circular(10),
                ),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    Text(
                      _costByPack && _packQty > 1
                          ? "1 dona kelish: ${formatUzs(unitCost)} so'm"
                          : (_weighed ? '1 $_unit dan foyda:' : '1 donadan foyda:'),
                      style: TextStyle(
                        fontSize: 11.5,
                        fontWeight: FontWeight.w700,
                        color: Theme.of(context).colorScheme.onSurfaceVariant,
                      ),
                    ),
                    Text(
                      profit >= 0
                          ? "+${formatUzs(profit)} so'm (${marginPct.toStringAsFixed(0)}%)"
                          : "${formatUzs(profit)} so'm (zarar!)",
                      style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w800,
                        color: profit >= 0
                            ? BariBizColors.kassaEmerald
                            : BariBizColors.danger,
                        fontFeatures: const [FontFeature.tabularFigures()],
                      ),
                    ),
                  ],
                ),
              ),
            ],

            const SizedBox(height: 10),

            // Initial Stock (Blok + Dona) & Min Stock
            Row(
              children: [
                if (_weighed)
                  Expanded(
                    flex: 2,
                    child: InputDecorator(
                      decoration: const InputDecoration(
                        labelText: 'Qoldiq (kirim/spisaniye orqali)',
                        isDense: true,
                      ),
                      child: Text(formatMeasured(_totalStockUnits, _unit)),
                    ),
                  )
                else ...[
                  if (_packQty > 1) ...[
                    Expanded(
                      child: TextField(
                        controller: _stockPacksCtrl,
                        keyboardType: TextInputType.number,
                        decoration: InputDecoration(
                          labelText: 'Qoldiq (blok)',
                          isDense: true,
                        ),
                        onChanged: (_) => setState(() {}),
                      ),
                    ),
                    const SizedBox(width: 8),
                  ],
                  Expanded(
                    child: TextField(
                      controller: _stockUnitsCtrl,
                      keyboardType: TextInputType.number,
                      decoration: InputDecoration(
                        labelText: _packQty > 1 ? '+ Dona' : 'Qoldiq (dona)',
                        isDense: true,
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                  ),
                ],
                const SizedBox(width: 8),
                Expanded(
                  child: TextField(
                    controller: _minStockCtrl,
                    keyboardType: _weighed
                        ? const TextInputType.numberWithOptions(decimal: true)
                        : TextInputType.number,
                    decoration: InputDecoration(
                      labelText: _weighed
                          ? 'Min ogohlantirish ($_unit)'
                          : 'Min ogohlantirish',
                      isDense: true,
                    ),
                  ),
                ),
              ],
            ),
            if (!_weighed) ...[
              const SizedBox(height: 8),
              Row(
                children: [
                  Expanded(
                    child: TextField(
                      controller: _minQtyCtrl,
                      keyboardType: TextInputType.number,
                      decoration: const InputDecoration(
                        labelText: 'Minimal qoldiq (dona)',
                        isDense: true,
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: TextField(
                      controller: _maxQtyCtrl,
                      keyboardType: TextInputType.number,
                      decoration: const InputDecoration(
                        labelText: 'Maksimal qoldiq (dona)',
                        isDense: true,
                      ),
                    ),
                  ),
                ],
              ),
            ],
            if (_packQty > 1 && _totalStockUnits > 0) ...[
              const SizedBox(height: 4),
              Text(
                'Jami boshlang\'ich qoldiq: $_totalStockUnits dona (${formatStockPacks(_totalStockUnits, _packQty)})',
                style: TextStyle(
                  fontSize: 11.5,
                  fontWeight: FontWeight.w700,
                  color: BariBizColors.omborOrange,
                ),
              ),
            ],

            const SizedBox(height: 4),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              activeThumbColor: Colors.white,
              activeTrackColor: BariBizColors.omborOrange,
              title: const Text(
                'Asl Belgisi (DataMatrix markirovka)',
                style: TextStyle(fontSize: 13, fontWeight: FontWeight.w700),
              ),
              value: _isMarked,
              onChanged: (v) => setState(() => _isMarked = v),
            ),
            if (widget.showTrackStock)
              SwitchListTile(
                key: const Key('track_stock_switch'),
                contentPadding: EdgeInsets.zero,
                dense: true,
                activeThumbColor: Colors.white,
                activeTrackColor: BariBizColors.omborOrange,
                title: const Text(
                  'Qoldiqsiz (taom)',
                  style: TextStyle(fontSize: 13, fontWeight: FontWeight.w700),
                ),
                subtitle: const Text(
                  "Qoldiq hisoblanmaydi: kirim va inventarizatsiyada ko'rinmaydi",
                  style: TextStyle(fontSize: 11),
                ),
                value: _isDish,
                onChanged: (v) => setState(() => _isDish = v),
              ),
            const SizedBox(height: 10),

            // Action Buttons
            if (!isEdit && widget.onSaveAndContinue != null)
              Row(
                children: [
                  Expanded(
                    child: OutlinedButton(
                      style: OutlinedButton.styleFrom(
                        foregroundColor: BariBizColors.omborOrange,
                        side: const BorderSide(
                          color: BariBizColors.omborOrange,
                        ),
                        minimumSize: const Size.fromHeight(48),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(14),
                        ),
                      ),
                      onPressed: _saving
                          ? null
                          : () => _handleSave(addAnother: true),
                      child: const Text(
                        'SAQLASH + YANA',
                        style: TextStyle(
                          fontSize: 12.5,
                          fontWeight: FontWeight.w800,
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: FilledButton.icon(
                      style: FilledButton.styleFrom(
                        backgroundColor: BariBizColors.omborOrange,
                        foregroundColor: Colors.white,
                        minimumSize: const Size.fromHeight(48),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(14),
                        ),
                      ),
                      onPressed: _saving
                          ? null
                          : () => _handleSave(addAnother: false),
                      icon: const Icon(Icons.check_rounded, size: 19),
                      label: const Text(
                        'SAQLASH',
                        style: TextStyle(
                          fontSize: 13,
                          fontWeight: FontWeight.w800,
                        ),
                      ),
                    ),
                  ),
                ],
              )
            else
              FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: BariBizColors.omborOrange,
                  foregroundColor: Colors.white,
                  minimumSize: const Size.fromHeight(48),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(14),
                  ),
                ),
                onPressed: _saving
                    ? null
                    : () => _handleSave(addAnother: false),
                icon: const Icon(Icons.save_outlined),
                label: Text(
                  isEdit ? "O'ZGARISHLARNI SAQLASH" : 'TOVARNI SAQLASH',
                  style: const TextStyle(fontWeight: FontWeight.w800),
                ),
              ),
          ],
        ),
      ),
    );
  }
}
