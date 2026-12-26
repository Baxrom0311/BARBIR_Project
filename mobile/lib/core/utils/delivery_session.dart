import '../../models/product.dart';
import 'intake_math.dart';

/// One product line of a delivery (kirim) session.
class DeliveryLine {
  const DeliveryLine({
    required this.intakeId,
    required this.product,
    required this.packs,
    required this.units,
    required this.enteredAsPackCost,
    required this.enteredPrice,
  });

  /// Becomes the `stock_intake` event id, so a re-submitted line is de-duplicated.
  final String intakeId;
  final Product product;
  final int packs;
  final int units;
  final bool enteredAsPackCost;
  final int enteredPrice;

  int get totalBase =>
      packs * (product.isWeighed ? 1 : product.effectivePackQty) + units;

  /// The cost of this line; 0 when the line is not valid (the confirm step reports why).
  int get totalCost {
    try {
      return calcIntake(
        product: product,
        packsQty: packs,
        unitsQty: units,
        enteredAsPackCost: enteredAsPackCost,
        enteredPrice: enteredPrice,
        paidUzs: 0,
      ).totalCost;
    } on Exception {
      return 0;
    }
  }

  DeliveryLine copyWith({int? packs, int? units, int? enteredPrice}) =>
      DeliveryLine(
        intakeId: intakeId,
        product: product,
        packs: packs ?? this.packs,
        units: units ?? this.units,
        enteredAsPackCost: enteredAsPackCost,
        enteredPrice: enteredPrice ?? this.enteredPrice,
      );
}

/// A delivery being entered: lines accumulate, the running total is always known and one confirm
/// books everything. Holds no UI state.
class DeliverySession {
  DeliverySession({this.supplier = ''});

  String supplier;
  final List<DeliveryLine> _lines = [];

  List<DeliveryLine> get lines => List.unmodifiable(_lines);
  bool get isEmpty => _lines.isEmpty;
  int get totalCost => _lines.fold(0, (s, l) => s + l.totalCost);
  int get totalBase => _lines.fold(0, (s, l) => s + l.totalBase);

  DeliveryLine? lineFor(String productId) {
    for (final l in _lines) {
      if (l.product.id == productId) return l;
    }
    return null;
  }

  /// Adds [line]; when the product is already on the list with the same price mode the quantities
  /// are added to that line (the existing line keeps its price). Returns the resulting line.
  DeliveryLine add(DeliveryLine line) {
    final i = _lines.indexWhere(
      (l) =>
          l.product.id == line.product.id &&
          l.enteredAsPackCost == line.enteredAsPackCost,
    );
    if (i < 0) {
      _lines.add(line);
      return line;
    }
    final cur = _lines[i];
    final merged = cur.copyWith(
      packs: cur.packs + line.packs,
      units: cur.units + line.units,
    );
    _lines[i] = merged;
    return merged;
  }

  /// Takes [packs] / [units] back off the product's line (the undo of an [add]); the line goes away
  /// when nothing is left.
  void subtract(String productId, {int packs = 0, int units = 0}) {
    final i = _lines.indexWhere((l) => l.product.id == productId);
    if (i < 0) return;
    final cur = _lines[i];
    final p = cur.packs - packs;
    final u = cur.units - units;
    if (p <= 0 && u <= 0) {
      _lines.removeAt(i);
    } else {
      _lines[i] = cur.copyWith(packs: p < 0 ? 0 : p, units: u < 0 ? 0 : u);
    }
  }

  void replace(DeliveryLine line) {
    final i = _lines.indexWhere((l) => l.intakeId == line.intakeId);
    if (i >= 0) _lines[i] = line;
  }

  void remove(String intakeId) =>
      _lines.removeWhere((l) => l.intakeId == intakeId);

  void clear() => _lines.clear();
}
