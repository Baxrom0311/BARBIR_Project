import 'package:baribiz_mobile/models/product.dart';
import 'package:flutter_test/flutter_test.dart';

// Profile sync (docs/SYNC_PROTOCOL.md "Profile sync"): the server's product JSON may now carry the tax codes
// (mxik, package_code, vat_percent). The phone ignores them, and its own product_upsert never sends them, so a
// phone edit can never wipe the codes a kassa or the web set (an absent field keeps the stored value).
void main() {
  test('product JSON with tax codes is read and the codes never travel back', () {
    final p = Product.fromJson({
      'id': 'p1',
      'name': 'Non',
      'barcode': '4780000000501',
      'pack_qty': 1,
      'stock_qty': 10,
      'sale_price': 4000,
      'is_active': true,
      'mxik': '02202001001000000',
      'package_code': '7',
      'vat_percent': 12,
    });
    expect(p.id, 'p1');
    expect(p.name, 'Non');
    expect(p.salePrice, 4000);
    final out = p.toJson();
    expect(out.containsKey('mxik'), isFalse);
    expect(out.containsKey('package_code'), isFalse);
    expect(out.containsKey('vat_percent'), isFalse);
  });
}
