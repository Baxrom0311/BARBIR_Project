/// Scanned code interpretation for the stocktake: plain barcodes and GS1 DataMatrix.
library;

class StocktakeCode {
  const StocktakeCode({required this.candidates, this.markingKey});

  /// Barcodes to look up in the catalog, most likely first.
  final List<String> candidates;

  /// Identity of a serialized GS1 code (`01<GTIN>21<serial>`), null for ordinary barcodes.
  final String? markingKey;
}

const _gs = '\x1d';
final _symbologyId = RegExp(r'^\](d2|C1|Q3|e0)');
final _gtinPrefix = RegExp(r'^01(\d{14})');
final _followingAi = RegExp(r'^(10|11|13|15|17|21|37|9[1-9])');

StocktakeCode parseStocktakeCode(String raw) {
  var code = raw.trim().replaceFirst(_symbologyId, '');
  while (code.startsWith(_gs)) {
    code = code.substring(1);
  }

  final match = _gtinPrefix.firstMatch(code);
  final rest = match == null ? '' : code.substring(match.end);
  final isGs1 =
      match != null &&
      (rest.isEmpty || code.contains(_gs) || _followingAi.hasMatch(rest));
  if (!isGs1) {
    return StocktakeCode(candidates: [if (code.isNotEmpty) code]);
  }

  final gtin = match.group(1)!;
  String? markingKey;
  // AI 21 (serial) ends at the group separator; the crypto tail after it is not part of the identity.
  if (rest.startsWith('21') && rest.length > 2) {
    markingKey = '01$gtin${rest.split(_gs).first}';
  }
  return StocktakeCode(
    candidates: gtinCandidates(gtin),
    markingKey: markingKey,
  );
}

/// GTIN-14 and the shorter forms a catalog may store it as (EAN-13, UPC-A, EAN-8).
List<String> gtinCandidates(String gtin14) => [
  if (gtin14.startsWith('0')) gtin14.substring(1),
  gtin14,
  if (gtin14.startsWith('00')) gtin14.substring(2),
  if (gtin14.startsWith('000000')) gtin14.substring(6),
];
