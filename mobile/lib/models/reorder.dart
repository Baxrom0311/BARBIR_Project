import 'product.dart';

/// One line of the order list (Buyurtma ro'yxati).
class ReorderItem {
  const ReorderItem({
    required this.product,
    required this.shortage,
    required this.suggested,
  });

  final Product product;

  /// Base units missing to reach `min_qty` (stock below zero counts from zero down).
  final int shortage;

  /// Base units to order: up to `max_qty`, or `min_qty * 2` when max is unset.
  final int suggested;
}

/// Base units to order for [p]: `max - stock`, or `min * 2 - stock` when max is unset. Never negative.
int suggestedOrderQty(Product p) {
  final target = p.maxQty > 0 ? p.maxQty : p.minQty * 2;
  final n = target - p.stockQty;
  return n < 0 ? 0 : n;
}

/// Active counted products with `min_qty > 0` and `stock <= min_qty`, the most short first.
List<ReorderItem> reorderList(Iterable<Product> products) {
  final out = <ReorderItem>[
    for (final p in products)
      if (p.isActive && !p.isWeighed && p.minQty > 0 && p.stockQty <= p.minQty)
        ReorderItem(
          product: p,
          shortage: p.minQty - p.stockQty,
          suggested: suggestedOrderQty(p),
        ),
  ];
  out.sort((a, b) {
    final c = b.shortage.compareTo(a.shortage);
    return c != 0 ? c : a.product.name.compareTo(b.product.name);
  });
  return out;
}

/// `3 blok 2 dona`, `3 blok`, `2 dona` (just `dona` when the pack is a single unit).
String formatBlokDona(int qty, int packQty) {
  final pq = packQty < 1 ? 1 : packQty;
  if (qty <= 0) return '0 dona';
  if (pq == 1) return '$qty dona';
  final packs = qty ~/ pq;
  final rem = qty % pq;
  if (packs == 0) return '$rem dona';
  if (rem == 0) return '$packs blok';
  return '$packs blok $rem dona';
}

/// `Coca-Cola 1L — yetishmaydi: 3 blok 2 dona (buyurtma: 10 blok)`.
String reorderLine(ReorderItem it) {
  final p = it.product;
  return '${p.name} — yetishmaydi: ${formatBlokDona(it.shortage, p.packQty)} '
      '(buyurtma: ${formatBlokDona(it.suggested, p.packQty)})';
}

/// Plain text of the whole order list for copying, one numbered line per product.
String reorderText(List<ReorderItem> items) {
  if (items.isEmpty) return "Buyurtma ro'yxati bo'sh";
  final b = StringBuffer("Buyurtma ro'yxati\n");
  for (var i = 0; i < items.length; i++) {
    b.writeln('${i + 1}. ${reorderLine(items[i])}');
  }
  return b.toString().trimRight();
}
