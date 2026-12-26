import 'package:flutter/material.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';

/// Uzbek labels and colours for the analytics screens. Pure functions (unit-tested).

String statusLabel(String s) => switch (s) {
  'fast' => 'Tez sotilyapti',
  'normal' => 'Me\'yorida',
  'slow' => 'Sekin',
  'stagnant' => 'Qotib qolgan',
  'dead' => "O'lik zaxira",
  'insufficient_data' => "Ma'lumot yetarli emas",
  _ => s,
};

Color statusColor(String s) => switch (s) {
  'fast' => BariBizColors.kassaEmerald,
  'normal' => BariBizColors.info,
  'slow' => BariBizColors.warning,
  'stagnant' => BariBizColors.omborOrange,
  'dead' => BariBizColors.danger,
  _ => BariBizColors.lightTextMuted,
};

/// Order shown in the filter chips.
const List<String> kStatusOrder = [
  'fast',
  'normal',
  'slow',
  'stagnant',
  'dead',
  'insufficient_data',
];

String insightTypeLabel(String t) => switch (t) {
  'reorder_soon' => 'Tez orada tugaydi',
  'overstock' => "Ortiqcha zaxira",
  'stagnant' => 'Qotib qolgan',
  'dead_stock' => "O'lik zaxira",
  'expiry_risk' => 'Yaroqlilik xavfi',
  'promo_candidate' => 'Aksiyaga nomzod',
  'margin_leak' => 'Foyda yo\'qolmoqda',
  'price_whatif_opportunity' => 'Narx imkoniyati',
  'data_gap' => "Ma'lumot yetishmaydi",
  _ => t,
};

IconData insightIcon(String t) => switch (t) {
  'reorder_soon' => Icons.add_shopping_cart_rounded,
  'overstock' => Icons.inventory_2_rounded,
  'stagnant' => Icons.hourglass_bottom_rounded,
  'dead_stock' => Icons.block_rounded,
  'expiry_risk' => Icons.event_busy_rounded,
  'promo_candidate' => Icons.local_offer_rounded,
  'margin_leak' => Icons.trending_down_rounded,
  'price_whatif_opportunity' => Icons.price_change_rounded,
  _ => Icons.info_outline_rounded,
};

Color severityColor(String s) => switch (s) {
  'critical' => BariBizColors.danger,
  'warning' => BariBizColors.warning,
  _ => BariBizColors.info,
};

String confidenceLabel(String c) => switch (c) {
  'high' => 'Ishonch: yuqori',
  'medium' => "Ishonch: o'rtacha",
  'low' => 'Ishonch: past',
  _ => '',
};

String shelfClassLabel(String c) => switch (c) {
  'fresh_1_3d' => '1-3 kun',
  'fresh_4_7d' => '4-7 kun',
  'chilled_1_4w' => '1-4 hafta',
  'ambient_1_6m' => '1-6 oy',
  'long_6m_plus' => '6 oydan ortiq',
  'nonperishable' => 'Buzilmaydi',
  _ => c,
};

String trendLabel(String trend, double? pct) {
  final p = pct == null ? '' : ' (${pct >= 0 ? '+' : ''}${pct.round()}%)';
  return switch (trend) {
    'up' => "O'sish$p",
    'down' => 'Pasayish$p',
    'flat' => 'Barqaror',
    _ => "Yetarli ma'lumot yo'q",
  };
}

/// "3.2" / "12" / "0.45": at most 2 decimals, trailing zeros removed, space as thousands separator.
String fmtNum(double v) {
  final neg = v < 0;
  final a = v.abs();
  final decimals = a >= 100 ? 0 : (a >= 10 ? 1 : 2);
  var s = a.toStringAsFixed(decimals);
  if (s.contains('.')) {
    s = s.replaceFirst(RegExp(r'0+$'), '').replaceFirst(RegExp(r'\.$'), '');
  }
  final parts = s.split('.');
  final whole = formatUzs(int.parse(parts[0]));
  return '${neg ? '-' : ''}$whole${parts.length > 1 ? '.${parts[1]}' : ''}';
}

String fmtQty(double v, String unit) => '${fmtNum(v)} $unit';

String fmtDays(double? d) {
  if (d == null) return '—';
  if (d >= 365) return '1 yildan ortiq';
  return '${fmtNum(d)} kun';
}

String fmtSom(int v) => "${formatUzs(v)} so'm";

String fmtRangeSom(double lo, double hi) =>
    "${formatUzs(lo.round())} … ${formatUzs(hi.round())} so'm";

String fmtRangeNum(double lo, double hi, String unit) =>
    '${fmtNum(lo)} … ${fmtNum(hi)} $unit';

const List<String> kWeekdaysSunFirst = ['Yak', 'Dush', 'Sesh', 'Chor', 'Pay', 'Jum', 'Shan'];
