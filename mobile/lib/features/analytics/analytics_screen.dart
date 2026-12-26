import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/services/analytics_api.dart';
import '../../core/state/app_controller.dart';
import 'analytics_format.dart';
import 'analytics_widgets.dart';
import 'cafe_stats_card.dart';
import 'product_analysis_sheet.dart';

/// "Tahlil" tab: recommendations feed + product list judged against each product's OWN sell-through cycle.
class AnalyticsScreen extends StatefulWidget {
  const AnalyticsScreen({super.key, required this.controller});
  final AppController controller;

  @override
  State<AnalyticsScreen> createState() => AnalyticsScreenState();
}

class AnalyticsScreenState extends State<AnalyticsScreen> {
  int _view = 0; // 0 = Tavsiyalar, 1 = Tovarlar
  bool _ai = false;
  bool _loadedOnce = false;

  bool _loadingInsights = false;
  String? _insightsError;
  InsightsPage? _insights;

  bool _loadingProducts = false;
  String? _productsError;
  List<ProductAnalysis> _products = const [];
  int _productsTotal = 0;
  final Set<String> _statuses = {};
  String _sort = 'profit';
  final _searchCtl = TextEditingController();
  Timer? _debounce;

  /// Called by the shell when the tab becomes visible: loads on first view only.
  void ensureLoaded() {
    if (_loadedOnce) return;
    _loadedOnce = true;
    unawaited(_refresh());
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _searchCtl.dispose();
    super.dispose();
  }

  Future<void> _refresh() async {
    await Future.wait([_loadInsights(), _loadProducts()]);
  }

  Future<void> _loadInsights() async {
    setState(() {
      _loadingInsights = true;
      _insightsError = null;
    });
    final r = await widget.controller.fetchInsights(ai: _ai);
    if (!mounted) return;
    setState(() {
      _loadingInsights = false;
      if (r.ok) {
        _insights = r.value;
      } else {
        _insightsError = r.message;
      }
    });
  }

  Future<void> _loadProducts() async {
    setState(() {
      _loadingProducts = true;
      _productsError = null;
    });
    final r = await widget.controller.fetchAnalyticsProducts(
      sort: _sort,
      statuses: _statuses.toList(),
      query: _searchCtl.text,
    );
    if (!mounted) return;
    setState(() {
      _loadingProducts = false;
      if (r.ok) {
        _products = r.value!.items;
        _productsTotal = r.value!.total;
      } else {
        _productsError = r.message;
      }
    });
  }

  Future<void> _toggleAi(bool on) async {
    if (on) {
      final ok = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('AI tushuntirish'),
          content: const Text(
            "Tahlil raqamlarini AI qisqa matnga aylantiradi. Tashqi AI xizmatiga faqat "
            "tovar nomlari va umumiy hisoblangan raqamlar yuboriladi. Mijozlar, telefonlar, "
            "chek rasmlari yuborilmaydi. Raqamlarni AI hisoblamaydi, faqat tushuntiradi.\n\n"
            "Oyiga cheklangan miqdorda ishlaydi.",
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Bekor'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Yoqish'),
            ),
          ],
        ),
      );
      if (ok != true || !mounted) return;
    }
    setState(() => _ai = on);
    await _loadInsights();
  }

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      bottom: false,
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 8, 4),
            child: Row(
              children: [
                const Expanded(
                  child: Text(
                    'Tahlil',
                    style: TextStyle(fontSize: 22, fontWeight: FontWeight.w900),
                  ),
                ),
                IconButton(
                  tooltip: 'Yangilash',
                  onPressed: (_loadingInsights || _loadingProducts) ? null : _refresh,
                  icon: const Icon(Icons.refresh_rounded),
                ),
              ],
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: SegmentedButton<int>(
              showSelectedIcon: false,
              segments: const [
                ButtonSegment(value: 0, label: Text('Tavsiyalar')),
                ButtonSegment(value: 1, label: Text('Tovarlar')),
              ],
              selected: {_view},
              onSelectionChanged: (s) => setState(() => _view = s.first),
            ),
          ),
          const SizedBox(height: 8),
          Expanded(child: _view == 0 ? _insightsView() : _productsView()),
        ],
      ),
    );
  }

  // ------------------------------------------------------------ insights

  Widget _insightsView() {
    final page = _insights;
    if (_insightsError != null && page == null) {
      return _ErrorBox(_insightsError!, onRetry: _loadInsights);
    }
    if (page == null) {
      // Not opened yet (the tab is built offstage): no animation until a load really runs.
      return _loadingInsights
          ? const Center(child: CircularProgressIndicator(strokeWidth: 2.5))
          : const SizedBox.shrink();
    }
    final s = page.summary;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final n = page.narrative;
    return RefreshIndicator(
      onRefresh: _loadInsights,
      child: ListView(
        padding: const EdgeInsets.fromLTRB(16, 4, 16, 24),
        children: [
          Row(
            children: [
              Expanded(child: StatTile('Daromad', fmtSom(s.revenue), hint: '${page.windowDays} kun')),
              const SizedBox(width: 8),
              Expanded(child: StatTile('Foyda', fmtSom(s.profit))),
              const SizedBox(width: 8),
              Expanded(
                child: StatTile(
                  "O'lik zaxira",
                  fmtSom(s.deadStockCapital),
                  hint: 'bog\'langan pul',
                ),
              ),
            ],
          ),
          // Kafe / fast-food do'konlarida kafe statistikasi (eski serverda 404 -> kartochka yashirin).
          if (widget.controller.isCafeMode) ...[
            const SizedBox(height: 10),
            CafeStatsCard(controller: widget.controller),
          ],
          const SizedBox(height: 10),
          Container(
            decoration: cardDecoration(context),
            child: SwitchListTile(
              dense: true,
              value: _ai,
              onChanged: _loadingInsights ? null : _toggleAi,
              title: const Text(
                'AI tushuntirish',
                style: TextStyle(fontWeight: FontWeight.w800),
              ),
              subtitle: const Text(
                "Raqamlarni oddiy tilda qisqa yozib beradi",
                style: TextStyle(fontSize: 12),
              ),
            ),
          ),
          if (_loadingInsights)
            const Padding(
              padding: EdgeInsets.only(top: 10),
              child: LinearProgressIndicator(minHeight: 3),
            ),
          if (_insightsError != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(_insightsError!, style: const TextStyle(color: Colors.redAccent)),
            ),
          if (n != null && n.summary.isNotEmpty) ...[
            const SizedBox(height: 10),
            _NarrativeCard(n),
          ],
          const SizedBox(height: 12),
          if (page.insights.isEmpty)
            _EmptyBox(
              s.products == 0
                  ? "Hozircha tovar yo'q."
                  : "Hozircha tavsiya yo'q. Tahlil sotuv tarixi to'planishi bilan paydo bo'ladi: "
                      "har bir tovar uchun kamida 5 kun sotuv va 14 kun kuzatuv kerak.",
            )
          else ...[
            for (final i in page.insights) ...[
              InsightCard(i, onTap: () => _openById(i.productId)),
              const SizedBox(height: 8),
            ],
            if (page.total > page.insights.length)
              Text(
                "Yana ${page.total - page.insights.length} ta tavsiya bor, eng muhimlari ko'rsatilgan.",
                style: TextStyle(fontSize: 12, color: muted),
              ),
          ],
        ],
      ),
    );
  }

  void _openById(String productId) {
    if (productId.isEmpty) return;
    final match = _products.where((p) => p.id == productId);
    if (match.isNotEmpty) {
      unawaited(showProductAnalysisSheet(context, widget.controller, match.first));
      return;
    }
    // Not in the loaded page: open with a stub; the sheet loads the detail itself.
    final stub = ProductAnalysis.fromJson({
      'product_id': productId,
      'name': _insights?.insights
              .firstWhere(
                (i) => i.productId == productId,
                orElse: () => const AnalyticsInsight(
                  type: '', productId: '', productName: '', severity: '',
                  confidence: '', title: '', action: '', impactUzs: 0,
                ),
              )
              .productName ??
          '',
      'status': 'normal',
    });
    unawaited(showProductAnalysisSheet(context, widget.controller, stub));
  }

  // ------------------------------------------------------------ products

  Widget _productsView() {
    final by = _insights?.summary.byStatus ?? const <String, int>{};
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 6),
          child: TextField(
            controller: _searchCtl,
            decoration: const InputDecoration(
              isDense: true,
              prefixIcon: Icon(Icons.search_rounded),
              hintText: 'Tovar nomi',
              border: OutlineInputBorder(),
            ),
            onChanged: (_) {
              _debounce?.cancel();
              _debounce = Timer(const Duration(milliseconds: 400), _loadProducts);
            },
          ),
        ),
        SizedBox(
          height: 40,
          child: ListView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 12),
            children: [
              for (final st in kStatusOrder)
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 4),
                  child: FilterChip(
                    selected: _statuses.contains(st),
                    label: Text(
                      by.containsKey(st)
                          ? '${statusLabel(st)} (${by[st]})'
                          : statusLabel(st),
                    ),
                    onSelected: (v) {
                      setState(() => v ? _statuses.add(st) : _statuses.remove(st));
                      unawaited(_loadProducts());
                    },
                  ),
                ),
            ],
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 2, 8, 0),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  '$_productsTotal ta tovar',
                  style: TextStyle(
                    fontSize: 12,
                    color: Theme.of(context).colorScheme.onSurfaceVariant,
                  ),
                ),
              ),
              PopupMenuButton<String>(
                tooltip: 'Saralash',
                initialValue: _sort,
                icon: const Icon(Icons.sort_rounded),
                onSelected: (v) {
                  setState(() => _sort = v);
                  unawaited(_loadProducts());
                },
                itemBuilder: (_) => const [
                  PopupMenuItem(value: 'profit', child: Text('Foyda bo\'yicha')),
                  PopupMenuItem(value: 'revenue', child: Text('Daromad bo\'yicha')),
                  PopupMenuItem(value: 'velocity', child: Text('Sotuv tezligi')),
                  PopupMenuItem(value: 'cover', child: Text('Zaxira yetishi (kam → ko\'p)')),
                  PopupMenuItem(value: 'stock_value', child: Text('Zaxira qiymati')),
                  PopupMenuItem(value: 'days_since_last_sale', child: Text('Oxirgi sotuvdan beri')),
                  PopupMenuItem(value: 'name', child: Text('Nomi bo\'yicha')),
                ],
              ),
            ],
          ),
        ),
        if (_loadingProducts) const LinearProgressIndicator(minHeight: 2),
        Expanded(
          child: _productsError != null && _products.isEmpty
              ? _ErrorBox(_productsError!, onRetry: _loadProducts)
              : _products.isEmpty && !_loadingProducts
              ? const _EmptyBox("Tovar topilmadi.")
              : RefreshIndicator(
                  onRefresh: _loadProducts,
                  child: ListView.separated(
                    padding: const EdgeInsets.fromLTRB(16, 4, 16, 24),
                    itemCount: _products.length,
                    separatorBuilder: (_, _) => const SizedBox(height: 8),
                    itemBuilder: (_, i) => _ProductRow(
                      _products[i],
                      onTap: () => showProductAnalysisSheet(
                        context,
                        widget.controller,
                        _products[i],
                      ),
                    ),
                  ),
                ),
        ),
      ],
    );
  }
}

class _ProductRow extends StatelessWidget {
  const _ProductRow(this.p, {required this.onTap});
  final ProductAnalysis p;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final sub = p.hasEnoughData
        ? '${fmtNum(p.velocityPerDay)} ${p.unit}/kun  •  qoldiq ${fmtQty(p.stock, p.unit)}  •  yetadi ${fmtDays(p.daysOfCover)}'
        : "${p.saleDays} kun sotilgan, ${p.availableDays} kun kuzatilgan";
    return Material(
      color: Colors.transparent,
      child: InkWell(
        borderRadius: BorderRadius.circular(16),
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.all(12),
          decoration: cardDecoration(context),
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
                      style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w800),
                    ),
                  ),
                  const SizedBox(width: 8),
                  StatusBadge(p.status),
                ],
              ),
              const SizedBox(height: 4),
              Text(sub, style: TextStyle(fontSize: 12, color: muted)),
              if (p.hasEnoughData) ...[
                const SizedBox(height: 4),
                Row(
                  children: [
                    Text(
                      'Foyda ${fmtSom(p.profit)}',
                      style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
                    ),
                    const Spacer(),
                    if (p.abc.isNotEmpty) MiniChip(p.abc),
                    if (p.xyz.isNotEmpty) ...[const SizedBox(width: 4), MiniChip(p.xyz)],
                  ],
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class _NarrativeCard extends StatelessWidget {
  const _NarrativeCard(this.n);
  final AnalyticsNarrative n;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: cardDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                n.isAi ? Icons.auto_awesome_rounded : Icons.notes_rounded,
                size: 18,
              ),
              const SizedBox(width: 6),
              Text(
                n.isAi ? 'AI xulosasi' : 'Qisqa xulosa',
                style: const TextStyle(fontWeight: FontWeight.w900),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Text(n.summary, style: const TextStyle(fontSize: 13)),
          for (final a in n.actions) ...[
            const SizedBox(height: 6),
            Text('${a.priority}. ${a.text}', style: const TextStyle(fontSize: 12.5)),
          ],
          if (!n.isAi && _aiNote(n.aiStatus) != null) ...[
            const SizedBox(height: 6),
            Text(_aiNote(n.aiStatus)!, style: TextStyle(fontSize: 11, color: muted)),
          ],
        ],
      ),
    );
  }

  String? _aiNote(String s) => switch (s) {
    'quota_exceeded' => "Oylik AI limiti tugadi, tayyor matn ko'rsatildi.",
    'plan_required' => "AI tushuntirish joriy tarifda yo'q.",
    'failed' => "AI hozir javob bermadi, tayyor matn ko'rsatildi.",
    'verification_failed' =>
      "AI matni raqamlar tekshiruvidan o'tmadi, tayyor matn ko'rsatildi.",
    'disabled' => "AI ulanmagan, tayyor matn ko'rsatildi.",
    _ => null,
  };
}

class _ErrorBox extends StatelessWidget {
  const _ErrorBox(this.message, {required this.onRetry});
  final String message;
  final Future<void> Function() onRetry;

  @override
  Widget build(BuildContext context) => Center(
    child: Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(message, textAlign: TextAlign.center),
          const SizedBox(height: 10),
          OutlinedButton(onPressed: onRetry, child: const Text('Qayta urinish')),
        ],
      ),
    ),
  );
}

class _EmptyBox extends StatelessWidget {
  const _EmptyBox(this.text);
  final String text;
  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.all(16),
    decoration: cardDecoration(context),
    child: Text(
      text,
      style: TextStyle(
        fontSize: 13,
        color: Theme.of(context).colorScheme.onSurfaceVariant,
      ),
    ),
  );
}
