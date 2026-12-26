import 'dart:math';

import 'package:flutter/services.dart';

import 'stocktake_code.dart';

/// Formats integer UZS amounts with spaces as thousands separators (e.g. `82000` -> `82 000`).
String formatUzs(int amount) {
  final neg = amount < 0;
  final digits = amount.abs().toString();
  final buf = StringBuffer();
  if (neg) buf.write('-');
  for (var i = 0; i < digits.length; i++) {
    if (i > 0 && (digits.length - i) % 3 == 0) {
      buf.write(' ');
    }
    buf.write(digits[i]);
  }
  return buf.toString();
}

/// Formats integer UZS amounts with explicit sign (`+18 000 so'm`, `-9 000 so'm`, `0 so'm`).
String formatSignedUzs(int amount) {
  if (amount > 0) return "+${formatUzs(amount)} so'm";
  return "${formatUzs(amount)} so'm";
}

/// Formats base unit quantity (`dona`) into readable `X blok + Y dona` (matches Desktop & Go).
///
/// Negative stock (owner-approved oversell on the desktop) is never split into packs: `Minus: -3 dona`.
String formatStockPacks(int stockQty, int packQty) {
  if (stockQty < 0) return 'Minus: $stockQty dona';
  final pq = packQty < 1 ? 1 : packQty;
  if (pq == 1 || stockQty == 0) {
    return '$stockQty dona';
  }
  final packs = stockQty ~/ pq;
  final rem = stockQty % pq;
  if (packs == 0) return '$rem dona';
  if (rem == 0) return '$packs blok';
  return '$packs blok + $rem dona';
}

/// Largest weighed quantity, same as the desktop POS: 100 000 000 g = 100 000 kg.
const int kMaxWeighedGrams = 100000000;

/// Uzbek error shown when a weighed quantity is above [kMaxWeighedGrams].
const String kWeighedLimitMessage =
    "Og'irlik 100 000 kg dan oshmasligi kerak (eng ko'pi bilan 100 000 000 g)";

/// The limit message for any measured unit (`kg` keeps [kWeighedLimitMessage]).
String weighedLimitMessage([String unit = 'kg']) => unit == 'kg'
    ? kWeighedLimitMessage
    : 'Miqdor 100 000 $unit dan oshmasligi kerak';

/// Parses a kg quantity typed by a user (comma or dot decimal, up to 3 decimals, non-negative)
/// into integer grams using integer arithmetic only. Returns null when the text is invalid.
int? parseKgToGrams(String raw) {
  final t = raw.trim().replaceAll(' ', '');
  final m = RegExp(r'^(\d{0,9})(?:[.,](\d{0,3}))?$').firstMatch(t);
  if (m == null) return null;
  final whole = m.group(1) ?? '';
  final frac = m.group(2) ?? '';
  if (whole.isEmpty && frac.isEmpty) return null;
  final w = whole.isEmpty ? 0 : int.parse(whole);
  final f = frac.isEmpty ? 0 : int.parse(frac.padRight(3, '0'));
  return w * 1000 + f;
}

/// Grams as kg text without unit: `12500` -> `12,5`, `1000` -> `1`, `1` -> `0,001`.
String formatKgNumber(int grams) {
  final neg = grams < 0;
  final g = grams.abs();
  final whole = g ~/ 1000;
  final frac = (g % 1000)
      .toString()
      .padLeft(3, '0')
      .replaceFirst(RegExp(r'0+$'), '');
  return '${neg ? '-' : ''}$whole${frac.isEmpty ? '' : ',$frac'}';
}

/// Grams as `12,5 kg`.
String formatKg(int grams) => '${formatKgNumber(grams)} kg';

/// Signed kg for differences (`+0,5 kg`, `-1,25 kg`, `0 kg`).
String formatSignedKg(int grams) =>
    grams > 0 ? '+${formatKg(grams)}' : formatKg(grams);

/// All product units. `dona` is counted in pieces (Blok + Dona); the rest are measured (thousandths).
const List<String> kProductUnits = ['dona', 'kg', 'litr', 'metr'];

/// True for `kg`, `litr` and `metr`: quantities are integer thousandths (g, ml, mm).
bool isMeasuredUnit(String? unit) =>
    unit == 'kg' || unit == 'litr' || unit == 'metr';

/// Normalizes a server/user unit. Unknown or absent means `dona`, except a weighed product (`kg`).
/// A weighed product is never `dona`.
String normalizeUnit(Object? raw, {bool isWeighed = false}) {
  final s = raw?.toString().trim().toLowerCase() ?? '';
  if (isMeasuredUnit(s)) return s;
  return isWeighed ? 'kg' : 'dona';
}

/// Thousandths as `12,5 kg` / `3,2 litr` / `7,5 metr`.
String formatMeasured(int milli, [String unit = 'kg']) =>
    '${formatKgNumber(milli)} $unit';

/// Measured stock level: like [formatMeasured] but negative stock reads `Minus: -1,5 kg`.
String formatMeasuredStock(int milli, [String unit = 'kg']) =>
    '${milli < 0 ? 'Minus: ' : ''}${formatMeasured(milli, unit)}';

/// Signed thousandths for differences (`+0,5 litr`, `-1,25 metr`).
String formatSignedMeasured(int milli, [String unit = 'kg']) =>
    milli > 0 ? '+${formatMeasured(milli, unit)}' : formatMeasured(milli, unit);

/// Parses a decimal typed by a user into integer thousandths (same rules as [parseKgToGrams]).
int? parseMeasured(String raw) => parseKgToGrams(raw);

/// Uzbek label of a unit for form fields: `Dona`, `Kg`, `Litr`, `Metr`.
String unitTitle(String unit) =>
    unit.isEmpty ? unit : unit[0].toUpperCase() + unit.substring(1);

/// "Today" in Uzbekistan (UTC+5, no DST): only its year/month/day are meaningful. The server counts
/// expiry days in Asia/Tashkent, so the phone must not use the device-local date.
DateTime tashkentToday([DateTime? nowUtc]) =>
    (nowUtc ?? DateTime.now()).toUtc().add(const Duration(hours: 5));

/// Days from [today] to a `YYYY-MM-DD` date (negative = already expired). Null when the date is invalid.
int? daysUntilDate(String? iso, DateTime today) {
  final t = (iso ?? '').trim();
  if (t.length < 10) return null;
  final d = DateTime.tryParse(t.substring(0, 10));
  if (d == null) return null;
  final a = DateTime.utc(d.year, d.month, d.day);
  final b = DateTime.utc(today.year, today.month, today.day);
  return a.difference(b).inDays;
}

/// Validates a `YYYY-MM-DD` date typed by a user. Empty is valid (no expiry); returns the clean text or null.
String? parseExpiryDate(String raw) {
  final t = raw.trim();
  if (!RegExp(r'^\d{4}-\d{2}-\d{2}$').hasMatch(t)) return null;
  final d = DateTime.tryParse(t);
  if (d == null) return null;
  String two(int v) => v.toString().padLeft(2, '0');
  // DateTime rolls 2026-02-31 over to March; reject that.
  if ('${d.year.toString().padLeft(4, '0')}-${two(d.month)}-${two(d.day)}' != t) {
    return null;
  }
  return t;
}

/// Value of [grams] at [pricePerKg] (so'm/kg): `round_half_away(price * grams / 1000)`, integers only.
int weighedValueUzs(int pricePerKg, int grams) {
  final n = pricePerKg * grams;
  final a = n.abs();
  final r = (a + 500) ~/ 1000;
  return n < 0 ? -r : r;
}

/// Splits base units (`dona`) into `(packs, remainderUnits)`.
(int packs, int units) splitToPacksAndUnits(int totalUnits, int packQty) {
  final pq = packQty < 1 ? 1 : packQty;
  if (totalUnits <= 0 || pq == 1) {
    return (0, totalUnits < 0 ? 0 : totalUnits);
  }
  return (totalUnits ~/ pq, totalUnits % pq);
}

/// Parsed scanner result supporting standard EAN-13/Code128 and GS1 DataMatrix (Asl Belgisi).
class ParsedBarcode {
  const ParsedBarcode({
    required this.barcode,
    this.markingCode,
    required this.raw,
    this.candidates = const [],
  });

  final String barcode;
  final String? markingCode;
  final String raw;

  /// Every form the catalog may store this code as, most likely first (GS1: EAN-13, GTIN-14, UPC-A,
  /// EAN-8). Empty means just [barcode].
  final List<String> candidates;

  List<String> get lookupCodes => candidates.isEmpty ? [barcode] : candidates;
}

/// Parses 1D barcodes and GS1 DataMatrix (`01<14-digit GTIN>21<serial>\x1d...`) identically to desktop Rust.
ParsedBarcode parseScannerCode(String raw) {
  final cleaned = raw.trim();
  const gs = '\x1d';
  final hasGs = cleaned.contains(gs);
  final looksLikeGs1 =
      cleaned.length >= 20 &&
      cleaned.startsWith('01') &&
      RegExp(r'^\d{14}$').hasMatch(cleaned.substring(2, 16)) &&
      cleaned.substring(16, 18) == '21';

  if (hasGs || looksLikeGs1) {
    final body = cleaned.startsWith(gs) ? cleaned.substring(1) : cleaned;
    if (body.length >= 16 && body.startsWith('01')) {
      final gtin14 = body.substring(2, 16);
      // Same candidate list as the stocktake parser: EAN-13 first, then GTIN-14, UPC-A and EAN-8, so a
      // short code stored in the catalog still matches.
      final forms = gtinCandidates(gtin14);
      final marking = body.replaceAll(gs, '<GS>');
      return ParsedBarcode(
        barcode: forms.first,
        markingCode: marking,
        raw: cleaned,
        candidates: forms,
      );
    }
  }
  return ParsedBarcode(barcode: cleaned, raw: cleaned);
}

/// Generates a time-ordered unique ID (`YYYYMMDDHHmmss-random`) compatible with Go/PostgreSQL TEXT PKs.
String generateUniqueId(String prefix) {
  final now = DateTime.now().toUtc();
  final ts = now.microsecondsSinceEpoch.toRadixString(36);
  final rand = Random.secure()
      .nextInt(0xFFFFFF)
      .toRadixString(36)
      .padLeft(5, '0');
  return '$prefix-$ts-$rand';
}

/// Formats UTC ISO string into Uzbekistan local time (`UTC+5`, `YYYY-MM-DD HH:MM`).
String formatTashkentDateTime(String iso) {
  final parsed = DateTime.tryParse(iso);
  if (parsed == null) return iso;
  final uzt = parsed.toUtc().add(const Duration(hours: 5));
  String two(int v) => v.toString().padLeft(2, '0');
  return '${uzt.year}-${two(uzt.month)}-${two(uzt.day)} ${two(uzt.hour)}:${two(uzt.minute)}';
}

/// Normalizes and strictly caps Uzbekistan phone numbers to `+998 XX XXX XX XX`
/// (exactly 9 local digits max after +998, ignoring non-digit characters).
String formatUzPhone(String raw) {
  final digits = raw.replaceAll(RegExp(r'[^0-9]'), '');
  String local;
  if (digits.startsWith('998')) {
    local = digits.substring(3);
  } else if (raw.trimLeft().startsWith('+') &&
      (digits == '9' || digits == '99')) {
    local = '';
  } else {
    local = digits;
  }
  if (local.length > 9) {
    local = local.substring(0, 9);
  }
  if (local.isEmpty) return '+998 ';
  final buf = StringBuffer('+998 ');
  for (var i = 0; i < local.length; i++) {
    if (i == 2 || i == 5 || i == 7) {
      buf.write(' ');
    }
    buf.write(local[i]);
  }
  return buf.toString();
}

const _validUzPrefixes = {
  '20',
  '33',
  '50',
  '55',
  '70',
  '77',
  '88',
  '90',
  '91',
  '93',
  '94',
  '95',
  '97',
  '98',
  '99',
  '61',
  '62',
  '65',
  '66',
  '67',
  '69',
  '71',
  '72',
  '73',
  '74',
  '75',
  '76',
  '78',
  '79',
};

/// Returns true only when [raw] contains a complete Uzbekistan phone number (`+998` + 9 digits)
/// with an official Uzbekistan mobile operator or regional landline prefix.
bool isValidUzPhone(String raw) {
  final formatted = formatUzPhone(raw);
  final digits = formatted.replaceAll(RegExp(r'[^0-9]'), '');
  if (digits.length != 12 || !digits.startsWith('998')) return false;
  final local = digits.substring(3);
  if (!_validUzPrefixes.contains(local.substring(0, 2))) return false;
  if (local.substring(2) == '0000000') return false;
  return true;
}

/// Live `TextInputFormatter` that enforces `+998 XX XXX XX XX` (max 9 local digits).
class UzPhoneInputFormatter extends TextInputFormatter {
  const UzPhoneInputFormatter();

  @override
  TextEditingValue formatEditUpdate(
    TextEditingValue oldValue,
    TextEditingValue newValue,
  ) {
    final formatted = formatUzPhone(newValue.text);
    return TextEditingValue(
      text: formatted,
      selection: TextSelection.collapsed(offset: formatted.length),
    );
  }
}
