import 'dart:convert';

import 'product.dart';

num? _num(Object? v) {
  if (v is num) return v;
  if (v is String) return num.tryParse(v.trim().replaceAll(',', '.'));
  return null;
}

int? _int(Object? v) => _num(v)?.round();

/// Monthly AI scan counter from `/ai/usage` or the receipt response.
class AiUsage {
  const AiUsage({
    required this.scansUsed,
    required this.scansLimit,
    this.resets = '',
  });

  final int scansUsed;
  final int scansLimit;
  final String resets;

  int get remaining => (scansLimit - scansUsed).clamp(0, scansLimit);
  bool get exhausted => scansLimit > 0 && scansUsed >= scansLimit;

  /// "Bu oy: 3/10"
  String get label => 'Bu oy: $scansUsed/$scansLimit';

  static AiUsage? fromJson(Object? j) {
    if (j is! Map) return null;
    final used = _int(j['scans_used']);
    final limit = _int(j['scans_limit']);
    if (used == null || limit == null) return null;
    return AiUsage(
      scansUsed: used,
      scansLimit: limit,
      resets: (j['resets'] ?? '').toString(),
    );
  }
}

class ReceiptMatch {
  const ReceiptMatch({
    required this.productId,
    required this.name,
    required this.barcode,
    required this.isWeighed,
    required this.score,
  });

  final String productId;
  final String name;
  final String barcode;
  final bool isWeighed;
  final double score;

  static ReceiptMatch? fromJson(Object? j) {
    if (j is! Map) return null;
    final id = (j['product_id'] ?? '').toString();
    if (id.isEmpty) return null;
    return ReceiptMatch(
      productId: id,
      name: (j['name'] ?? '').toString(),
      barcode: (j['barcode'] ?? '').toString(),
      isWeighed: j['is_weighed'] == true,
      score: (_num(j['score']) ?? 0).toDouble().clamp(0.0, 1.0),
    );
  }
}

/// Allowed rounding drift between `qty * price` and a printed line total (so'm).
int lineTolerance(int total) {
  final t = (total.abs() * 0.005).round();
  return t < 1 ? 1 : t;
}

class ReceiptLine {
  ReceiptLine({
    required this.idx,
    required this.name,
    required this.qty,
    required this.unit,
    required this.unitPrice,
    required this.total,
    this.serverFlags = const {},
    this.matches = const [],
    this.product,
    this.matchScore,
    this.skipped = false,
  });

  final int idx;
  String name;
  double? qty;
  String unit;
  int? unitPrice;
  int? total;
  final Set<String> serverFlags;
  final List<ReceiptMatch> matches;

  /// The local product chosen for this line (null = unmatched).
  Product? product;

  /// Score of the suggestion that [product] came from (null after a manual pick).
  double? matchScore;
  bool skipped;

  static ReceiptLine? fromJson(Object? j, int fallbackIdx) {
    if (j is! Map) return null;
    final price = _num(j['unit_price']);
    final total = _num(j['total']);
    return ReceiptLine(
      idx: _int(j['idx']) ?? fallbackIdx,
      name: (j['name'] ?? '').toString().trim(),
      qty: _num(j['qty'])?.toDouble(),
      unit: (j['unit'] ?? 'boshqa').toString(),
      unitPrice: price?.round(),
      total: total?.round(),
      serverFlags: {
        if (j['flags'] is List)
          ...(j['flags'] as List).map((e) => e.toString()),
      },
      matches: [
        if (j['matches'] is List)
          for (final m in (j['matches'] as List)) ?ReceiptMatch.fromJson(m),
      ],
    );
  }

  /// Total used for sums: the printed one, else `qty * price`.
  int get effectiveTotal {
    if (total != null) return total!;
    if (qty != null && unitPrice != null) return (qty! * unitPrice!).round();
    return 0;
  }

  /// Recomputes the line total after qty/price were edited by hand.
  void recomputeTotal() {
    if (qty != null && unitPrice != null) {
      total = (qty! * unitPrice!).round();
    }
  }

  bool get _weighed => product?.isWeighed ?? false;

  bool get qtyValid {
    final q = qty;
    if (q == null || q <= 0) return false;
    if (_weighed) return true;
    return q == q.roundToDouble();
  }

  /// Short Uzbek reasons shown on the yellow line (empty = clean).
  List<String> get issues {
    final out = <String>[];
    if (qty == null || qty! <= 0) {
      out.add('Miqdor yo\'q');
    } else if (!_weighed && product != null && !qtyValid) {
      out.add('Miqdor butun bo\'lishi kerak');
    }
    if (unitPrice == null) out.add('Narx yo\'q');
    if (qty != null && unitPrice != null && total != null) {
      final calc = (qty! * unitPrice!).round();
      if ((calc - total!).abs() > lineTolerance(total!)) {
        out.add('Miqdor × narx ≠ summa');
      }
    }
    if (serverFlags.contains('unit_unknown')) out.add('Birlik noaniq');
    if (serverFlags.contains('low_confidence')) out.add("Aniq o'qilmadi");
    final p = product;
    if (p == null) {
      out.add('Mahsulot tanlanmagan');
    } else {
      if (matchScore != null && matchScore! < 0.6) out.add('Moslik past');
      if (p.isWeighed && unit != p.unit && unit != 'boshqa') {
        out.add('Tovar ${p.unit} da, chekda: $unit');
      } else if (!p.isWeighed && unit == 'kg') {
        out.add('Tovar donada, chekda: kg');
      }
    }
    return out;
  }

  /// A line the approval cannot accept as-is (only for lines that are not skipped).
  bool get blocking =>
      product == null || !qtyValid || unitPrice == null || unitPrice! < 0;

  /// Intake inputs for this line, or null while it is [blocking].
  ReceiptIntakeLine? toIntake(String intakeId) {
    final p = product;
    final q = qty;
    final price = unitPrice;
    if (p == null || q == null || price == null || !qtyValid || price < 0) {
      return null;
    }
    if (p.isWeighed) {
      return ReceiptIntakeLine(
        intakeId: intakeId,
        product: p,
        packsQty: 0,
        unitsQty: (q * 1000).round(),
        enteredAsPackCost: false,
        enteredPrice: price,
      );
    }
    final n = q.round();
    if (unit == 'blok' && p.effectivePackQty > 1) {
      return ReceiptIntakeLine(
        intakeId: intakeId,
        product: p,
        packsQty: n,
        unitsQty: 0,
        enteredAsPackCost: true,
        enteredPrice: price,
      );
    }
    return ReceiptIntakeLine(
      intakeId: intakeId,
      product: p,
      packsQty: 0,
      unitsQty: n,
      enteredAsPackCost: false,
      enteredPrice: price,
    );
  }
}

/// Inputs for one intake line, in the exact shape the manual intake sheet produces.
class ReceiptIntakeLine {
  const ReceiptIntakeLine({
    required this.intakeId,
    required this.product,
    required this.packsQty,
    required this.unitsQty,
    required this.enteredAsPackCost,
    required this.enteredPrice,
  });

  final String intakeId;
  final Product product;
  final int packsQty;
  final int unitsQty;
  final bool enteredAsPackCost;
  final int enteredPrice;
}

class ReceiptDraft {
  ReceiptDraft({
    required this.docType,
    required this.supplier,
    required this.date,
    required this.lines,
    required this.discount,
    required this.total,
    this.serverSumOk = true,
    this.warnings = const [],
    this.usage,
  });

  String docType;
  String supplier;
  String date;
  final List<ReceiptLine> lines;
  int discount;
  int? total;
  final bool serverSumOk;
  final List<String> warnings;
  final AiUsage? usage;

  /// Parses the `/ai/receipt` 200 body. Returns null when the shape is unusable.
  /// [products] resolves suggested product ids to local products (unknown ids are ignored).
  static ReceiptDraft? parse(String body, List<Product> products) {
    final Object? j;
    try {
      j = jsonDecode(body);
    } on FormatException {
      return null;
    }
    if (j is! Map || j['items'] is! List) return null;
    final byId = {for (final p in products) p.id: p};
    final lines = <ReceiptLine>[];
    var i = 0;
    for (final raw in (j['items'] as List)) {
      final l = ReceiptLine.fromJson(raw, i++);
      if (l == null) continue;
      for (final m in l.matches) {
        final p = byId[m.productId];
        if (p != null) {
          l.product = p;
          l.matchScore = m.score;
          break;
        }
      }
      lines.add(l);
    }
    final checks = j['checks'];
    final supplier = (j['supplier'] ?? '').toString().trim();
    final date = (j['date'] ?? '').toString().trim();
    return ReceiptDraft(
      docType: (j['doc_type'] ?? 'boshqa').toString(),
      supplier: supplier == 'null' ? '' : supplier,
      date: date == 'null' ? '' : date,
      lines: lines,
      discount: _int(j['discount']) ?? 0,
      total: _int(j['total']),
      serverSumOk: checks is Map ? checks['sum_ok'] != false : true,
      warnings: [
        if (j['warnings'] is List) ...(j['warnings'] as List).map((e) => '$e'),
      ],
      usage: AiUsage.fromJson(j['usage']),
    );
  }

  List<ReceiptLine> get included => [
    for (final l in lines)
      if (!l.skipped) l,
  ];

  /// Sum of every line still on the document (what the receipt total should equal, after discount).
  int get documentSum => lines.fold(0, (s, l) => s + l.effectiveTotal);

  /// Sum of the lines that will actually be booked.
  int get includedSum => included.fold(0, (s, l) => s + l.effectiveTotal);

  /// Recomputed locally after every edit; the server `sum_ok` is only the starting point.
  bool get sumMismatch {
    final t = total;
    if (t == null) return false;
    return (documentSum - discount - t).abs() > lineTolerance(t);
  }

  int? get sumDifference =>
      total == null ? null : documentSum - discount - total!;

  int get unmatchedCount => included.where((l) => l.product == null).length;

  int get blockingCount => included.where((l) => l.blocking).length;

  /// Approval needs at least one line to book and no blocking line.
  bool get canApprove => included.isNotEmpty && blockingCount == 0;

  /// Intake lines for approval. Ids are `<receiptId>-<n>`, so approving the same draft twice
  /// produces the same ids (the controller skips ids it already booked).
  List<ReceiptIntakeLine> buildIntakes(String receiptId) {
    final out = <ReceiptIntakeLine>[];
    for (final l in included) {
      final it = l.toIntake('$receiptId-${l.idx}');
      if (it != null) out.add(it);
    }
    return out;
  }

  String get notes => 'Chekdan (AI)${date.isEmpty ? '' : ', sana: $date'}';
}
