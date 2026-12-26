import 'dart:math';

/// EAN-13 check digit of the first 12 digits.
int ean13CheckDigit(String twelveDigits) {
  var sum = 0;
  for (var i = 0; i < 12; i++) {
    final d = twelveDigits.codeUnitAt(i) - 0x30;
    sum += i.isEven ? d : d * 3;
  }
  return (10 - sum % 10) % 10;
}

/// In-store (restricted circulation) EAN-13: prefix `200` + 9 random digits + check digit.
String randomInternalBarcode(Random random) {
  final body = StringBuffer('200');
  for (var i = 0; i < 9; i++) {
    body.write(random.nextInt(10));
  }
  final twelve = body.toString();
  return '$twelve${ean13CheckDigit(twelve)}';
}

/// A fresh internal barcode that [exists] reports as unused. Random (not time based) so it never wraps
/// and two phones never agree by accident; it still checks every candidate against the known catalog.
/// Throws after [maxTries] unusable candidates (practically impossible) instead of reusing a code.
String generateInternalBarcode(
  bool Function(String code) exists, {
  Random? random,
  int maxTries = 200,
}) {
  final r = random ?? Random.secure();
  for (var i = 0; i < maxTries; i++) {
    final code = randomInternalBarcode(r);
    if (!exists(code)) return code;
  }
  throw Exception("Shtrix-kod yaratib bo'lmadi, qayta urining");
}
