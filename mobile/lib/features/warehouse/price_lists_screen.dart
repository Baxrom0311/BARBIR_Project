import 'package:flutter/material.dart';

import '../../core/services/price_lists_api.dart';
import '../../core/state/app_controller.dart';
import '../../core/utils/formatters.dart';
import '../../models/price_lists.dart';

/// Narx ro'yxatlari (module `wholesale`), read-only: the lists (Chakana + Ulgurji, Usta ...), the products priced
/// in each with their quantity tiers, and the customers assigned to a list. Edited on the kassa.
class PriceListsScreen extends StatefulWidget {
  const PriceListsScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<PriceListsScreen> createState() => _PriceListsScreenState();
}

class _PriceListsScreenState extends State<PriceListsScreen> {
  PriceListsFetch<PriceLists>? _result;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _result = null);
    final r = await widget.controller.fetchPriceLists();
    if (mounted) setState(() => _result = r);
  }

  @override
  Widget build(BuildContext context) {
    final r = _result;
    return Scaffold(
      appBar: AppBar(
        title: const Text("Narx ro'yxatlari", style: TextStyle(fontSize: 20, fontWeight: FontWeight.w900)),
        actions: [IconButton(tooltip: 'Yangilash', onPressed: _load, icon: const Icon(Icons.refresh))],
      ),
      body: switch (r) {
        null => const Center(child: CircularProgressIndicator()),
        PriceListsFetch(unsupported: true) => const _Message(
          "Narx ro'yxatlari faqat bulut serverda ko'rinadi. Ro'yxatlar kassada (Ombor > Narx ro'yxatlari) tuziladi.",
        ),
        PriceListsFetch(data: final PriceLists data) => RefreshIndicator(onRefresh: _load, child: _body(data)),
        _ => _Message(_failText(r, "Narx ro'yxatlari yuklanmadi")),
      },
    );
  }

  Widget _body(PriceLists data) {
    final tiles = <Widget>[
      _ListTileCard(
        title: 'Chakana',
        subtitle: 'Asosiy narx (tovar narxi) va miqdor narxlari',
        trailing: '${data.customersOf('').length} mijoz',
        onTap: () => _open(kRetailPriceListId, 'Chakana', data),
      ),
      for (final l in data.lists)
        _ListTileCard(
          title: l.name,
          subtitle: '${l.products} ta tovarga narx berilgan',
          trailing: '${data.customersOf(l.id).length} mijoz',
          onTap: () => _open(l.id, l.name, data),
        ),
    ];
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        if (data.lists.isEmpty)
          const Padding(
            padding: EdgeInsets.only(bottom: 12),
            child: Text("Hozircha nomli ro'yxat yo'q. Kassada Ombor > Narx ro'yxatlari orqali qo'shiladi."),
          ),
        ...tiles,
      ],
    );
  }

  void _open(String id, String name, PriceLists data) {
    Navigator.of(context).push<void>(
      MaterialPageRoute(
        builder: (_) => PriceListDetailScreen(
          controller: widget.controller,
          listId: id,
          listName: name,
          customers: data.customersOf(id == kRetailPriceListId ? '' : id),
        ),
      ),
    );
  }
}

/// Products of one list with their list price and quantity tiers, plus the list's customers.
class PriceListDetailScreen extends StatefulWidget {
  const PriceListDetailScreen({
    super.key,
    required this.controller,
    required this.listId,
    required this.listName,
    this.customers = const [],
  });

  final AppController controller;
  final String listId;
  final String listName;
  final List<PriceListCustomer> customers;

  @override
  State<PriceListDetailScreen> createState() => _PriceListDetailScreenState();
}

class _PriceListDetailScreenState extends State<PriceListDetailScreen> {
  PriceListsFetch<List<ProductPrice>>? _result;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _result = null);
    final r = await widget.controller.fetchProductPrices(widget.listId);
    if (mounted) setState(() => _result = r);
  }

  @override
  Widget build(BuildContext context) {
    final r = _result;
    return Scaffold(
      appBar: AppBar(title: Text(widget.listName, style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w900))),
      body: switch (r) {
        null => const Center(child: CircularProgressIndicator()),
        PriceListsFetch(data: final List<ProductPrice> rows) => RefreshIndicator(
          onRefresh: _load,
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              if (rows.isEmpty)
                const Padding(
                  padding: EdgeInsets.only(bottom: 12),
                  child: Text("Bu ro'yxatda alohida narx berilgan tovar yo'q: hamma tovar chakana narxda."),
                ),
              for (final p in rows) _PriceRow(p: p, retail: widget.listId == kRetailPriceListId),
              if (widget.customers.isNotEmpty) ...[
                const SizedBox(height: 16),
                Text('Mijozlar (${widget.customers.length})', style: const TextStyle(fontWeight: FontWeight.w900)),
                for (final c in widget.customers)
                  ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: const Icon(Icons.person_outline),
                    title: Text(c.name),
                    subtitle: c.phone.isEmpty ? null : Text(c.phone),
                  ),
              ],
            ],
          ),
        ),
        _ => _Message(_failText(r, 'Yuklanmadi')),
      },
    );
  }
}

/// Message of a failed / unsupported fetch.
String _failText(PriceListsFetch<Object?>? r, String fallback) {
  if (r != null && r.unsupported) return "Narx ro'yxatlari faqat bulut serverda ko'rinadi.";
  return r?.error ?? fallback;
}

class _PriceRow extends StatelessWidget {
  const _PriceRow({required this.p, required this.retail});

  final ProductPrice p;
  final bool retail;

  @override
  Widget build(BuildContext context) {
    final per = p.measured ? '/${p.unit}' : '';
    final lines = <String>[
      'Chakana: ${formatUzs(p.salePrice)} so\'m$per',
      for (final t in p.tiers) '${p.qtyText(t.minQty)}+ ${p.unit}: ${formatUzs(t.price)} so\'m$per',
    ];
    return Card(
      margin: const EdgeInsets.only(bottom: 8),
      child: ListTile(
        title: Text(p.productName.isEmpty ? p.productId : p.productName, style: const TextStyle(fontWeight: FontWeight.w800)),
        subtitle: Text(lines.join('\n')),
        isThreeLine: lines.length > 1,
        trailing: retail || p.price == null
            ? null
            : Text('${formatUzs(p.price!)} so\'m$per', style: const TextStyle(fontWeight: FontWeight.w900)),
      ),
    );
  }
}

class _ListTileCard extends StatelessWidget {
  const _ListTileCard({required this.title, required this.subtitle, required this.trailing, required this.onTap});

  final String title;
  final String subtitle;
  final String trailing;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Card(
    margin: const EdgeInsets.only(bottom: 8),
    child: ListTile(
      title: Text(title, style: const TextStyle(fontWeight: FontWeight.w900)),
      subtitle: Text(subtitle),
      trailing: Text(trailing),
      onTap: onTap,
    ),
  );
}

class _Message extends StatelessWidget {
  const _Message(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Center(
    child: Padding(padding: const EdgeInsets.all(24), child: Text(text, textAlign: TextAlign.center)),
  );
}
