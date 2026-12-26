/// Pure quantity math of the Blok / Dona steppers (UI-free, unit-tested).

const int kMaxStepperQty = 999999;

/// `current + delta`, kept inside `[min, max]`.
int stepQty(
  int current,
  int delta, {
  int min = 0,
  int max = kMaxStepperQty,
}) {
  final v = current + delta;
  if (v < min) return min;
  if (v > max) return max;
  return v;
}

/// Moves whole packs out of the loose units: `(packs, units)` with `units < packQty` and the same
/// total of base units. A pack size of 1 (or less) never folds.
({int packs, int units}) foldPacks(int packs, int units, int packQty) {
  if (packQty <= 1 || units < packQty) return (packs: packs, units: units);
  return (packs: packs + units ~/ packQty, units: units % packQty);
}

/// Total base units of `packs` blok and `units` dona.
int totalBaseUnits(int packs, int units, int packQty) =>
    packs * (packQty < 1 ? 1 : packQty) + units;

/// Quick-add chips for the Dona stepper: `+1 +6 +12`, plus the product's own pack size when it is
/// small enough to be useful (for example 24).
List<int> donaChips(int packQty) {
  final out = <int>{1, 6, 12};
  if (packQty > 1 && packQty <= 48) out.add(packQty);
  return out.toList()..sort();
}

/// Quick-add chips for the Blok stepper.
List<int> blokChips() => const [1, 5, 10];

/// Margin in percent over the cost price, rounded to one decimal place (`null` without a cost).
/// `(sale - cost) / cost * 100`.
double? marginPercent(int salePrice, int costPrice) {
  if (costPrice <= 0) return null;
  final raw = (salePrice - costPrice) * 1000 / costPrice;
  return raw.roundToDouble() / 10;
}
