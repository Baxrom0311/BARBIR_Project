import 'package:flutter/material.dart';

import '../../core/services/shifts_api.dart';
import '../../core/theme/app_theme.dart';

/// `Kassa 2`, or just `Kassa` for an old shift that carries no kassa number.
String kassaLabel(int kassaNo) => kassaNo > 0 ? 'Kassa $kassaNo' : 'Kassa';

/// Uzbek labels, colours and time formatting for the Smenalar screens. Pure functions (unit-tested).

/// Filter chips: label + the `status` query value (null = all).
const List<({String label, String? status})> kShiftFilters = [
  (label: 'Hammasi', status: null),
  (label: 'Topshirilmagan', status: 'pending'),
  (label: 'Ochiq', status: 'open'),
  (label: 'Unutilgan', status: 'forgotten'),
];

/// Tashkent is UTC+5 all year (no daylight saving).
DateTime toTashkent(DateTime utc) => utc.toUtc().add(const Duration(hours: 5));

String _two(int n) => n.toString().padLeft(2, '0');

/// "20.12 14:30", or "—" for null.
String fmtShiftTime(DateTime? utc) {
  if (utc == null) return '—';
  final t = toTashkent(utc);
  return '${_two(t.day)}.${_two(t.month)} ${_two(t.hour)}:${_two(t.minute)}';
}

/// "20.12 08:00 – 20.12 18:00" or "20.12 08:00 – hozir" for an open shift.
String fmtShiftPeriod(ShiftView s) {
  final from = fmtShiftTime(s.openedAt);
  if (s.closedAt == null) return '$from – hozir';
  final a = s.openedAt == null ? null : toTashkent(s.openedAt!);
  final b = toTashkent(s.closedAt!);
  final sameDay =
      a != null && a.year == b.year && a.month == b.month && a.day == b.day;
  final to = sameDay
      ? '${_two(b.hour)}:${_two(b.minute)}'
      : fmtShiftTime(s.closedAt);
  return '$from – $to';
}

/// Status badges of a shift, in order (primary first). Each is (label, colour).
List<({String label, Color color})> shiftBadges(ShiftView s) {
  final out = <({String label, Color color})>[];
  if (s.isOpen) {
    out.add(
      s.isForgotten
          ? (label: 'UNUTILGAN', color: BariBizColors.danger)
          : (label: 'OCHIQ', color: BariBizColors.kassaEmerald),
    );
    return out;
  }
  if (s.isAccepted) {
    out.add((label: 'QABUL QILINDI', color: BariBizColors.kassaEmerald));
  } else if (s.isPending) {
    out.add((label: 'TOPSHIRILMAGAN', color: BariBizColors.omborOrange));
  }
  if (!s.counted && !s.isAccepted) {
    out.add((label: 'SANALMAGAN', color: BariBizColors.warning));
  }
  return out;
}

enum DiffKind { short, over, even }

DiffKind diffKind(int diff) =>
    diff < 0 ? DiffKind.short : (diff > 0 ? DiffKind.over : DiffKind.even);

String diffLabel(int diff) => switch (diffKind(diff)) {
  DiffKind.short => 'KAM',
  DiffKind.over => 'ORTIQ',
  DiffKind.even => 'MOS',
};

Color diffColor(int diff) => switch (diffKind(diff)) {
  DiffKind.short => BariBizColors.danger,
  DiffKind.over => BariBizColors.info,
  DiffKind.even => BariBizColors.kassaEmerald,
};

String closeKindLabel(String kind) => switch (kind) {
  'by_other' => "Boshqa kassir yopgan (sanalmagan)",
  'forced' => "Egasi majburan yopgan (sanalmagan)",
  _ => 'Kassirning o\'zi yopgan',
};

String cashOpLabel(String kind) => switch (kind) {
  'out' => 'Kassadan chiqim',
  'in' => 'Kassaga kirim',
  'transfer_out' => "Boshqa kassaga o'tkazildi",
  'transfer_in' => "Boshqa kassadan o'tkazildi",
  _ => kind,
};
