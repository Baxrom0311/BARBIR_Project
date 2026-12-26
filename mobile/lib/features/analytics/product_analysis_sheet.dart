import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/services/analytics_api.dart';
import '../../core/state/app_controller.dart';
import '../../core/utils/formatters.dart';
import 'analytics_format.dart';
import 'analytics_widgets.dart';

/// Bottom sheet with the full analysis of one product plus the "narxni o'zgartirsam" calculator.
Future<void> showProductAnalysisSheet(
  BuildContext context,
  AppController controller,
  ProductAnalysis summary,
) {
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    showDragHandle: true,
    builder: (_) => ProductAnalysisSheet(controller: controller, summary: summary),
  );
}

class ProductAnalysisSheet extends StatefulWidget {
  const ProductAnalysisSheet({
    super.key,
    required this.controller,
    required this.summary,
  });
  final AppController controller;
  final ProductAnalysis summary;

  @override
  State<ProductAnalysisSheet> createState() => _ProductAnalysisSheetState();
}

class _ProductAnalysisSheetState extends State<ProductAnalysisSheet> {
  ProductDetail? _detail;
  String? _error;
  bool _loading = true;

  final _priceCtl = TextEditingController();
  WhatIf? _whatIf;
  String? _whatIfError;
  bool _whatIfLoading = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _priceCtl.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    final r = await widget.controller.fetchProductDetail(widget.summary.id);
    if (!mounted) return;
    setState(() {
      _loading = false;
      if (r.ok) {
        _detail = r.value;
      } else {
        _error = r.message;
      }
    });
  }

  Future<void> _calc() async {
    final price = int.tryParse(_priceCtl.text.replaceAll(RegExp(r'\D'), ''));
    if (price == null || price <= 0) {
      setState(() => _whatIfError = "Narxni so'mda kiriting");
      return;
    }
    FocusScope.of(context).unfocus();
    setState(() {
      _whatIfLoading = true;
      _whatIfError = null;
      _whatIf = null;
    });
    final r = await widget.controller.fetchWhatIf(widget.summary.id, price);
    if (!mounted) return;
    setState(() {
      _whatIfLoading = false;
      if (r.ok) {
        _whatIf = r.value;
      } else {
        _whatIfError = r.message;
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final p = _detail?.product ?? widget.summary;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final inset = MediaQuery.of(context).viewInsets.bottom;
    return Padding(
      padding: EdgeInsets.only(bottom: inset),
      child: ListView(
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
        shrinkWrap: true,
        children: [
          Text(
            p.name,
            style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w900),
          ),
          const SizedBox(height: 6),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              StatusBadge(p.status),
              if (p.abc.isNotEmpty) MiniChip('ABC: ${p.abc}'),
              if (p.xyz.isNotEmpty) MiniChip('XYZ: ${p.xyz}'),
              if (p.category.isNotEmpty) MiniChip(p.category),
            ],
          ),
          const SizedBox(height: 12),
          if (!p.hasEnoughData) _NoData(p),
          if (p.hasEnoughData) ..._metrics(p, muted),
          if (_loading)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 18),
              child: Center(child: CircularProgressIndicator(strokeWidth: 2.5)),
            ),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 12),
              child: Row(
                children: [
                  Expanded(
                    child: Text(_error!, style: const TextStyle(color: Colors.redAccent)),
                  ),
                  TextButton(onPressed: _load, child: const Text('Qayta')),
                ],
              ),
            ),
          if (_detail != null) ..._detailParts(_detail!, muted),
          if (p.hasEnoughData) ..._whatIfSection(p, muted),
        ],
      ),
    );
  }

  List<Widget> _metrics(ProductAnalysis p, Color muted) {
    final cycle = p.ownCycleDays;
    final cover = p.daysOfCover;
    final overCycle = cycle != null && cover != null && cycle > 0
        ? 'o\'z davridan ${fmtNum(cover / cycle)} marta'
        : null;
    return [
      GridView.count(
        crossAxisCount: 2,
        shrinkWrap: true,
        physics: const NeverScrollableScrollPhysics(),
        mainAxisSpacing: 8,
        crossAxisSpacing: 8,
        childAspectRatio: 2.3,
        children: [
          StatTile(
            'Sotuv tezligi',
            '${fmtNum(p.velocityPerDay)} ${p.unit}/kun',
            hint: trendLabel(p.trend, p.trendChangePct),
          ),
          StatTile(
            'Qoldiq',
            fmtQty(p.stock, p.unit),
            hint: 'Yetadi: ${fmtDays(cover)}',
          ),
          StatTile(
            "O'z aylanish davri",
            fmtDays(cycle),
            hint: overCycle ?? 'Zaxira / davr',
          ),
          StatTile(
            "Oxirgi sotuv",
            p.daysSinceLastSale == null ? '—' : '${p.daysSinceLastSale} kun oldin',
          ),
          StatTile("Daromad", fmtSom(p.revenue)),
          StatTile(
            'Foyda',
            fmtSom(p.profit),
            hint: p.marginPct == null ? null : 'Marja ${fmtNum(p.marginPct!)}%',
          ),
        ],
      ),
      const SizedBox(height: 6),
      Text(
        "${p.saleDays} kun sotilgan, ${p.availableDays} kun omborda bo'lgan"
        "${p.stockoutDays > 0 ? ', ${p.stockoutDays} kun tugab qolgan' : ''}. "
        "Tezlik faqat tovar omborda bo'lgan kunlar bo'yicha hisoblanadi.",
        style: TextStyle(fontSize: 11.5, color: muted),
      ),
      if (p.dataGaps.isNotEmpty)
        Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Text(
            "Eslatma: ${p.dataGaps.map(_gapLabel).join(', ')}",
            style: const TextStyle(fontSize: 11.5, color: Colors.orange),
          ),
        ),
    ];
  }

  String _gapLabel(String g) => switch (g) {
    'negative_stock_reconstructed' => "qoldiq tarixida manfiy joylar tuzatildi",
    'cost_price_missing' => 'tannarx kiritilmagan, foyda aniq emas',
    _ => g,
  };

  List<Widget> _detailParts(ProductDetail d, Color muted) {
    final p = d.product;
    final out = <Widget>[];
    if (p.weekdayIndex.length == 7) {
      out
        ..add(const SizedBox(height: 14))
        ..add(const _SectionTitle('Hafta kunlari bo\'yicha talab'))
        ..add(WeekdayBars(p.weekdayIndex))
        ..add(
          Text(
            "1.0 = o'rtacha kun. Baland ustun: shu kuni ko'proq sotiladi.",
            style: TextStyle(fontSize: 11, color: muted),
          ),
        );
    }
    final e = p.expiry;
    if (e != null) {
      final c = e.risk == 'high'
          ? Colors.redAccent
          : (e.risk == 'watch' ? Colors.orange : Colors.green);
      out
        ..add(const SizedBox(height: 14))
        ..add(const _SectionTitle('Yaroqlilik (taxminiy)'))
        ..add(
          Container(
            padding: const EdgeInsets.all(12),
            decoration: cardDecoration(context),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  switch (e.risk) {
                    'high' => 'Xavf yuqori',
                    'watch' => 'Kuzatib turing',
                    _ => 'Xavf yo\'q',
                  },
                  style: TextStyle(fontWeight: FontWeight.w800, color: c),
                ),
                const SizedBox(height: 4),
                Text(
                  "Tovar turi: yaroqlilik ${shelfClassLabel(e.shelfClass)}. "
                  "Eng eski partiya ${e.oldestAgeDays} kunlik"
                  "${e.unitsAtRisk > 0 ? ', ${fmtQty(e.unitsAtRisk, p.unit)} (${fmtNum(e.atRiskPct)}%) xavf ostida' : ''}.",
                  style: const TextStyle(fontSize: 12.5),
                ),
                const SizedBox(height: 4),
                Text(
                  "Bu taxmin: aniq yaroqlilik sanasi kiritilmagan. Partiya yoshi va tovar turidan hisoblangan.",
                  style: TextStyle(fontSize: 11, color: muted),
                ),
              ],
            ),
          ),
        );
    }
    final promo = p.promo;
    if (promo != null) {
      out
        ..add(const SizedBox(height: 14))
        ..add(const _SectionTitle('Aksiya tavsiyasi'))
        ..add(
          Container(
            padding: const EdgeInsets.all(12),
            decoration: cardDecoration(context),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  "Chegirma ${fmtNum(promo.discountLow)}–${fmtNum(promo.discountHigh)}%: "
                  "${fmtSom(promo.priceAtHigh)} … ${fmtSom(promo.priceAtLow)}",
                  style: const TextStyle(fontWeight: FontWeight.w800, fontSize: 13),
                ),
                const SizedBox(height: 4),
                Text(
                  promo.reason == 'expiry_risk'
                      ? "Sabab: yaroqlilik xavfi. Tannarxdan pastga tushmaydi."
                      : "Sabab: zaxira uzoq yetadi, marja yetarli. Chegirma tannarxdan yuqori qoladi (chegirmada marja ${fmtNum(promo.marginAtHigh)}%).",
                  style: const TextStyle(fontSize: 12),
                ),
                Text(
                  "Bog'langan kapital: ${fmtSom(promo.capitalAtCost)}",
                  style: TextStyle(fontSize: 11.5, color: muted),
                ),
                if (promo.whatifHigh != null && promo.whatifHigh!.isOk)
                  Padding(
                    padding: const EdgeInsets.only(top: 6),
                    child: _WhatIfView(promo.whatifHigh!, unit: p.unit, compact: true),
                  ),
              ],
            ),
          ),
        );
    }
    if (d.insights.isNotEmpty) {
      out
        ..add(const SizedBox(height: 14))
        ..add(const _SectionTitle('Tavsiyalar'));
      for (final i in d.insights) {
        out
          ..add(InsightCard(i))
          ..add(const SizedBox(height: 8));
      }
    }
    return out;
  }

  List<Widget> _whatIfSection(ProductAnalysis p, Color muted) {
    return [
      const SizedBox(height: 14),
      const _SectionTitle("Narxni o'zgartirsam nima bo'ladi?"),
      Row(
        children: [
          Expanded(
            child: TextField(
              controller: _priceCtl,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              decoration: InputDecoration(
                isDense: true,
                border: const OutlineInputBorder(),
                labelText: "Yangi narx (so'm${isMeasuredUnit(p.unit) ? ', 1 ${p.unit}' : ''})",
                hintText: 'Hozir: ${fmtSom(p.salePrice)}',
              ),
              onSubmitted: (_) => _calc(),
            ),
          ),
          const SizedBox(width: 8),
          FilledButton(
            onPressed: _whatIfLoading ? null : _calc,
            child: _whatIfLoading
                ? const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : const Text('Hisobla'),
          ),
        ],
      ),
      if (_whatIfError != null)
        Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Text(_whatIfError!, style: const TextStyle(color: Colors.redAccent)),
        ),
      if (_whatIf != null)
        Padding(
          padding: const EdgeInsets.only(top: 8),
          child: _WhatIfView(_whatIf!, unit: p.unit),
        ),
    ];
  }
}

class _NoData extends StatelessWidget {
  const _NoData(this.p);
  final ProductAnalysis p;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: cardDecoration(context),
      child: Text(
        "Hozircha bu tovar bo'yicha ma'lumot kam: ${p.saleDays} kun sotilgan, "
        "${p.availableDays} kun omborda bo'lgan. Ishonchli tahlil uchun kamida 5 kun sotuv "
        "va 14 kun kuzatuv kerak. Shuning uchun maslahat berilmaydi.",
        style: const TextStyle(fontSize: 12.5),
      ),
    );
  }
}

class _SectionTitle extends StatelessWidget {
  const _SectionTitle(this.text);
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 6),
    child: Text(
      text,
      style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w900),
    ),
  );
}

/// Renders a what-if result: always ranges, confidence and assumptions; refusal states are explained.
class _WhatIfView extends StatelessWidget {
  const _WhatIfView(this.w, {required this.unit, this.compact = false});
  final WhatIf w;
  final String unit;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    if (!w.isOk) {
      final msg = switch (w.status) {
        'insufficient_data' =>
          "Bu tovar bo'yicha ma'lumot yetarli emas, shuning uchun taxmin berilmaydi.",
        'out_of_range' =>
          "Narx hozirgisidan 50% dan ko'p farq qiladi. Ishonchli taxmin uchun yaqinroq narx kiriting.",
        _ => "Narx noto'g'ri.",
      };
      return Text(msg, style: const TextStyle(fontSize: 12.5, color: Colors.orange));
    }
    final rows = <(String, String)>[
      if (w.unitsPerDay != null)
        (
          'Sotuv (kuniga)',
          '${fmtRangeNum(w.unitsPerDay!.low, w.unitsPerDay!.high, unit)}  (hozir ${fmtNum(w.unitsPerDayNow)})',
        ),
      if (w.profitPerDay != null)
        (
          'Foyda (kuniga)',
          '${fmtRangeSom(w.profitPerDay!.low, w.profitPerDay!.high)}  (hozir ${fmtSom(w.profitPerDayNow)})',
        ),
      if (!compact && w.revenuePerDay != null)
        (
          'Daromad (kuniga)',
          '${fmtRangeSom(w.revenuePerDay!.low, w.revenuePerDay!.high)}  (hozir ${fmtSom(w.revenuePerDayNow)})',
        ),
    ];
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: cardDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final r in rows)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(r.$1, style: TextStyle(fontSize: 11.5, color: muted)),
                  Text(r.$2, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w700)),
                ],
              ),
            ),
          Wrap(
            spacing: 6,
            children: [
              MiniChip(confidenceLabel(w.confidence)),
              MiniChip(
                w.source == 'own_history'
                    ? "Tovarning o'z tarixidan"
                    : "Umumiy qoida asosida (taxminiy)",
              ),
            ],
          ),
          if (!compact && w.assumptions.isNotEmpty) ...[
            const SizedBox(height: 6),
            for (final a in w.assumptions)
              Text('• $a', style: TextStyle(fontSize: 11, color: muted)),
          ],
          const SizedBox(height: 4),
          Text(
            "Bu va'da emas, taxmin oralig'i.",
            style: TextStyle(fontSize: 11, color: muted, fontStyle: FontStyle.italic),
          ),
        ],
      ),
    );
  }
}
