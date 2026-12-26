import '../../models/product.dart';
import 'formatters.dart';

/// Result of the exact Blok/Dona intake math (shared by manual intake and the AI receipt approval).
class IntakeCalc {
  const IntakeCalc({
    required this.packQty,
    required this.totalBaseQty,
    required this.unitCost,
    required this.packCost,
    required this.totalCost,
  });

  final int packQty;
  final int totalBaseQty;
  final int unitCost;
  final int packCost;
  final int totalCost;
}

/// Validates and computes one intake line. Throws [Exception] with an Uzbek message on invalid input.
/// Measured (kg/litr/metr): `unitsQty` is thousandths, price is so'm per whole unit, never per pack.
IntakeCalc calcIntake({
  required Product product,
  required int packsQty,
  required int unitsQty,
  required bool enteredAsPackCost,
  required int enteredPrice,
  required int paidUzs,
}) {
  if (packsQty < 0 || unitsQty < 0) {
    throw Exception("Kirim miqdori manfiy bo'lishi mumkin emas");
  }
  final weighed = product.isWeighed;
  final pq = weighed ? 1 : product.effectivePackQty;
  final totalBaseQty = packsQty * pq + unitsQty;
  if (totalBaseQty <= 0) {
    throw Exception("Kirim miqdori 0 dan katta bo'lishi kerak");
  }
  if (weighed &&
      (totalBaseQty > kMaxWeighedGrams ||
          product.stockQty + totalBaseQty > kMaxWeighedGrams)) {
    throw Exception(weighedLimitMessage(product.unit));
  }
  if (enteredPrice < 0 || paidUzs < 0) {
    throw Exception("Narx yoki to'lov summasi manfiy bo'lishi mumkin emas");
  }
  final int unitCost;
  final int packCost;
  final int totalCost;
  if (enteredAsPackCost && !weighed) {
    unitCost = (enteredPrice + (pq ~/ 2)) ~/ pq;
    packCost = enteredPrice;
    totalCost = packsQty * enteredPrice + unitsQty * unitCost;
  } else {
    unitCost = enteredPrice;
    packCost = enteredPrice * pq;
    totalCost = product.valueOf(totalBaseQty, enteredPrice);
  }
  if (paidUzs > totalCost) {
    throw Exception(
      "To'langan summa (${formatUzs(paidUzs)}) jami kirim summasidan (${formatUzs(totalCost)}) katta bo'lishi mumkin emas",
    );
  }
  return IntakeCalc(
    packQty: pq,
    totalBaseQty: totalBaseQty,
    unitCost: unitCost,
    packCost: packCost,
    totalCost: totalCost,
  );
}

/// The `stock_intake` outbox payload (the single source of truth for its shape).
Map<String, dynamic> buildIntakePayload({
  required String intakeId,
  required Product product,
  required String supplierName,
  required int packsQty,
  required int unitsQty,
  required IntakeCalc calc,
  required int paidUzs,
  required String notes,
  required String createdBy,
  required String createdAt,
  String? expiryDate,
}) {
  return {
    'id': intakeId,
    'supplier_id': null,
    'supplier_name': supplierName.trim().isEmpty
        ? "Umumiy ta'minotchi"
        : supplierName.trim(),
    'product_id': product.id,
    'product_name': product.name,
    'barcode': product.barcode,
    'packs_qty': packsQty,
    'units_qty': unitsQty,
    'pack_qty': calc.packQty,
    'total_base_qty': calc.totalBaseQty,
    'unit_cost': calc.unitCost,
    'pack_cost': calc.packCost,
    'total_cost': calc.totalCost,
    'paid_uzs': paidUzs,
    'debt_uzs': calc.totalCost - paidUzs,
    'notes': notes.trim(),
    'created_by': createdBy,
    'created_at': createdAt,
    if (expiryDate != null && expiryDate.isNotEmpty) 'expiry_date': expiryDate,
  };
}
