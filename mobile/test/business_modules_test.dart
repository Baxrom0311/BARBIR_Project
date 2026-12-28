import 'package:flutter_test/flutter_test.dart';

import 'package:baribiz_mobile/models/business_modules.dart';

void main() {
  group('BusinessModules', () {
    test('unknown or never configured hides nothing', () {
      expect(BusinessModules.unknown.has('nasiya'), isTrue);
      final legacy = BusinessModules.fromJson({
        'business_type': 'grocery',
        'configured': false,
        'effective': ['pack_units'],
      });
      expect(legacy.has('nasiya'), isTrue);
      expect(legacy.has('reorder'), isTrue);
      expect(BusinessModules.fromJson({}).has('reorder'), isTrue);
    });

    test('a configured profile shows only its effective modules', () {
      final m = BusinessModules.fromJson({
        'business_type': 'clothing',
        'configured': true,
        'modules': {'nasiya': false},
        'effective': ['price_tags'],
      });
      expect(m.businessType, 'clothing');
      expect(m.businessTypeLabel, 'Kiyim');
      expect(m.has('price_tags'), isTrue);
      expect(m.has('nasiya'), isFalse);
      expect(m.has('reorder'), isFalse);
      // cache round trip
      final back = BusinessModules.fromJson(m.toJson());
      expect(back.configured, isTrue);
      expect(back.effective, {'price_tags'});
    });

    test('shop and unknown types read as grocery', () {
      expect(BusinessModules.fromJson({'business_type': 'shop'}).businessType, 'grocery');
      expect(BusinessModules.fromJson({'business_type': 'bar'}).businessType, 'grocery');
      expect(BusinessModules.fromJson({'business_type': 'building'}).businessTypeLabel, 'Qurilish');
    });
  });
}
