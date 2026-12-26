import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/reorder.dart';
import 'package:flutter_test/flutter_test.dart';

Product prod(
  String name, {
  int stock = 0,
  int pack = 6,
  int min = 0,
  int max = 0,
  bool active = true,
}) => Product(
  id: name,
  name: name,
  barcode: name,
  category: 'x',
  packQty: pack,
  stockQty: stock,
  minStockQty: 0,
  costPrice: 0,
  salePrice: 1,
  isMarked: false,
  isActive: active,
  createdAt: '',
  updatedAt: '',
  minQty: min,
  maxQty: max,
);

void main() {
  test('min_qty / max_qty parse, default to 0 and serialize', () {
    final j = prod('a', min: 12, max: 48).toJson();
    expect(j['min_qty'], 12);
    expect(j['max_qty'], 48);
    final old = Product.fromJson({'id': '1', 'name': 'n'});
    expect(old.minQty, 0);
    expect(old.maxQty, 0);
    final p = Product.fromJson({'id': '1', 'min_qty': 5, 'max_qty': 20});
    expect((p.minQty, p.maxQty), (5, 20));
  });

  test('suggestedOrderQty uses max, else min*2', () {
    expect(suggestedOrderQty(prod('a', stock: 10, min: 12, max: 48)), 38);
    expect(suggestedOrderQty(prod('a', stock: 10, min: 12)), 14);
    expect(suggestedOrderQty(prod('a', stock: -4, min: 12)), 28);
  });

  test('reorderList filters and sorts', () {
    final l = reorderList([
      prod('unset', stock: 0),
      prod('ok', stock: 50, min: 12),
      prod('edge', stock: 12, min: 12),
      prod('low', stock: 2, min: 12),
      prod('off', stock: 0, min: 12, active: false),
    ]);
    expect(l.map((e) => e.product.name), ['low', 'edge']);
    expect(l.first.shortage, 10);
  });

  test('formatBlokDona and text', () {
    expect(formatBlokDona(0, 6), '0 dona');
    expect(formatBlokDona(5, 6), '5 dona');
    expect(formatBlokDona(12, 6), '2 blok');
    expect(formatBlokDona(20, 6), '3 blok 2 dona');
    expect(formatBlokDona(7, 1), '7 dona');
    final l = reorderList([prod('Cola', stock: 2, min: 12, max: 48)]);
    expect(
      reorderText(l),
      "Buyurtma ro'yxati\n1. Cola — yetishmaydi: 1 blok 4 dona (buyurtma: 7 blok 4 dona)",
    );
    expect(reorderText([]), "Buyurtma ro'yxati bo'sh");
  });
}
