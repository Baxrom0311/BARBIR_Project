import '../services/shifts_api.dart';

/// The owner's "Bugun" figures, computed from the shifts the server already returns
/// (`GET /api/v1/shifts`). There is no per-day sales endpoint yet, so a shift counts for today when it is
/// open now, or when it closed today (an overnight shift counts for the day it closed).
class TodaySummary {
  const TodaySummary({
    required this.sales,
    required this.salesCount,
    required this.profit,
    required this.openShifts,
    required this.cashInDrawers,
    required this.shiftCount,
  });

  /// Revenue (cash + card + debt sales) of today's shifts.
  final int sales;
  final int salesCount;

  /// Sum of the shifts' net profit.
  final int profit;
  final int openShifts;

  /// Expected cash of the shifts that are still open.
  final int cashInDrawers;

  /// How many shifts contributed.
  final int shiftCount;

  static const empty = TodaySummary(
    sales: 0,
    salesCount: 0,
    profit: 0,
    openShifts: 0,
    cashInDrawers: 0,
    shiftCount: 0,
  );
}

DateTime _tashkent(DateTime t) => t.toUtc().add(const Duration(hours: 5));

bool _sameDay(DateTime a, DateTime b) =>
    a.year == b.year && a.month == b.month && a.day == b.day;

/// True when [s] belongs to the Tashkent day of [now].
bool isTodayShift(ShiftView s, DateTime now) {
  if (s.isOpen) return true;
  final today = _tashkent(now);
  final at = s.closedAt ?? s.openedAt;
  return at != null && _sameDay(_tashkent(at), today);
}

/// Adds up today's shifts. [now] is injected so tests are deterministic.
TodaySummary computeToday(List<ShiftView> shifts, DateTime now) {
  var sales = 0, count = 0, profit = 0, open = 0, cash = 0, n = 0;
  for (final s in shifts) {
    if (!isTodayShift(s, now)) continue;
    n++;
    sales += s.revenue;
    count += s.salesCount;
    profit += s.netProfit;
    if (s.isOpen) {
      open++;
      cash += s.expectedCash;
    }
  }
  return TodaySummary(
    sales: sales,
    salesCount: count,
    profit: profit,
    openShifts: open,
    cashInDrawers: cash,
    shiftCount: n,
  );
}

/// Today's headline figures from the server's own report (`/reports/today`). The open-shift numbers are
/// not part of that report, so they come from the shifts-based [shifts] summary.
TodaySummary summaryFromReport(TodayReport r, TodaySummary shifts) =>
    TodaySummary(
      sales: r.salesTotal,
      salesCount: r.receipts,
      profit: r.profit,
      openShifts: shifts.openShifts,
      cashInDrawers: shifts.cashInDrawers,
      shiftCount: shifts.shiftCount,
    );

/// "N qatorda tannarx yo'q" note, or null when every sold line has a cost.
String? costMissingNote(int lines) =>
    lines > 0 ? "$lines qatorda tannarx yo'q" : null;

/// The attention chips of the dashboard.
enum TodayAlertKind {
  low,
  out,
  expiring,
  pendingHandover,
  forgottenShift,
  rejectedSync,
}

class TodayAlert {
  const TodayAlert(this.kind, this.count);
  final TodayAlertKind kind;
  final int count;

  String get label => switch (kind) {
    TodayAlertKind.low => 'Kam qolgan',
    TodayAlertKind.out => 'Tugagan',
    TodayAlertKind.expiring => 'Muddati yaqin',
    TodayAlertKind.pendingHandover => 'Smena topshirilmagan',
    TodayAlertKind.forgottenShift => 'Smena unutilgan',
    TodayAlertKind.rejectedSync => 'Rad etilgan amal',
  };
}

/// Only the non-zero alerts, most urgent first (rejected sync events lose data, so they lead).
List<TodayAlert> buildTodayAlerts({
  required int low,
  required int out,
  required int expiring,
  required int pendingHandover,
  required int forgottenShifts,
  required int rejectedSync,
}) {
  final all = [
    TodayAlert(TodayAlertKind.rejectedSync, rejectedSync),
    TodayAlert(TodayAlertKind.pendingHandover, pendingHandover),
    TodayAlert(TodayAlertKind.forgottenShift, forgottenShifts),
    TodayAlert(TodayAlertKind.out, out),
    TodayAlert(TodayAlertKind.low, low),
    TodayAlert(TodayAlertKind.expiring, expiring),
  ];
  return [
    for (final a in all)
      if (a.count > 0) a,
  ];
}

/// The default tolerance (so'm) between the owner's count and the cashier's before a second tap is needed.
const int kHandoverTolerance = 10000;

/// True when [entered] is further from [reference] than [tolerance] and the owner should confirm twice.
bool needsExtraConfirm(
  int entered,
  int reference, {
  int tolerance = kHandoverTolerance,
}) => (entered - reference).abs() > tolerance;
