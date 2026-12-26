import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:http/http.dart' as http;

import 'sync_logic.dart';

/// Owner shifts ("Smenalar") client: list, summary, detail, accept handover.
/// Contract: docs/superpowers/specs/2026-12-20-cashier-shifts-design.md. Parsing is tolerant: a missing or
/// null field never crashes the screen.

enum ShiftsError {
  unauthorized,
  sessionRevoked,
  rateLimited,
  notAvailable,
  notFound,
  badRequest,
  conflict,
  timeout,
  network,
  server,
  badResponse,
}

String shiftsErrorMessage(ShiftsError e) {
  switch (e) {
    case ShiftsError.unauthorized:
      return "Ruxsat yo'q. Qurilmani qayta ulang";
    case ShiftsError.sessionRevoked:
      return kSessionRevokedMessage;
    case ShiftsError.rateLimited:
      return "Juda ko'p so'rov. Birozdan keyin qayta urinib ko'ring";
    case ShiftsError.notAvailable:
      return "Smenalar bu serverda hali yoqilmagan";
    case ShiftsError.notFound:
      return 'Smena topilmadi';
    case ShiftsError.badRequest:
      return "So'rov noto'g'ri";
    case ShiftsError.conflict:
      return "Bu smena allaqachon qabul qilingan yoki hali yopilmagan";
    case ShiftsError.timeout:
      return "Javob kechikdi. Qayta urinib ko'ring";
    case ShiftsError.network:
      return "Internet yo'q yoki server bilan aloqa uzildi";
    case ShiftsError.server:
      return "Serverda xatolik. Birozdan keyin qayta urinib ko'ring";
    case ShiftsError.badResponse:
      return "Server noto'g'ri javob berdi";
  }
}

class ShiftsResult<T> {
  const ShiftsResult.ok(this.value) : error = null, detail = '';
  const ShiftsResult.fail(this.error, {this.detail = ''}) : value = null;
  final T? value;
  final ShiftsError? error;

  /// Plain text the server sent with the error (shown as is when present).
  final String detail;
  bool get ok => error == null;
  String get message => detail.isNotEmpty ? detail : shiftsErrorMessage(error!);
}

// ---------------------------------------------------------------- parsing helpers

int _i(Object? v) => v is num ? v.round() : 0;
int? _iN(Object? v) => v is num ? v.round() : null;
String _s(Object? v) => v is String ? v : '';
bool _b(Object? v, {bool def = false}) => v is bool ? v : def;
Map<String, dynamic> _m(Object? v) =>
    v is Map ? v.cast<String, dynamic>() : const {};
List<Map<String, dynamic>> _l(Object? v) => v is List
    ? [
        for (final e in v)
          if (e is Map) e.cast<String, dynamic>(),
      ]
    : const [];
DateTime? _t(Object? v) {
  if (v is! String || v.isEmpty) return null;
  return DateTime.tryParse(v)?.toUtc();
}

class CashOp {
  const CashOp({
    required this.id,
    required this.kind,
    required this.amount,
    required this.reason,
    required this.note,
    required this.createdBy,
    required this.createdAt,
  });
  final String id;
  final String kind; // out | in | transfer_out | transfer_in
  final int amount;
  final String reason;
  final String note;
  final String createdBy;
  final DateTime? createdAt;

  /// True when the op takes cash out of the drawer.
  bool get isOutgoing => kind == 'out' || kind == 'transfer_out';

  factory CashOp.fromJson(Map<String, dynamic> j) => CashOp(
    id: _s(j['id']),
    kind: _s(j['kind']),
    amount: _i(j['amount_uzs']),
    reason: _s(j['reason']),
    note: _s(j['note']),
    createdBy: _s(j['created_by']),
    createdAt: _t(j['created_at']),
  );
}

class ShiftView {
  const ShiftView({
    required this.id,
    required this.shiftNumber,
    required this.cashierName,
    required this.openedAt,
    required this.closedAt,
    required this.openingCash,
    required this.expectedCash,
    required this.actualCash,
    required this.cashDiff,
    required this.cashSales,
    required this.cardSales,
    required this.debtSales,
    required this.refunds,
    required this.salesCount,
    required this.netProfit,
    required this.status,
    required this.kassaNo,
    required this.closedBy,
    required this.closeKind,
    required this.counted,
    required this.handoverStatus,
    required this.handoverCash,
    required this.handoverAt,
    required this.handoverBy,
    required this.isForgotten,
    required this.attention,
    required this.cashOps,
    this.cashDiffReason = '',
  });

  final String id;
  final int shiftNumber;
  final String cashierName;
  final DateTime? openedAt;
  final DateTime? closedAt;
  final int openingCash;
  final int expectedCash;
  final int actualCash;
  final int cashDiff;
  final int cashSales;
  final int cardSales;
  final int debtSales;
  final int refunds;
  final int salesCount;
  final int netProfit;
  final String status; // open | closed
  final int kassaNo;
  final String closedBy;
  final String closeKind; // normal | by_other | forced
  final bool counted;
  final String handoverStatus; // none | pending | accepted
  final int? handoverCash;
  final DateTime? handoverAt;
  final String handoverBy;
  final bool isForgotten;
  final List<String> attention;
  final List<CashOp> cashOps;

  /// Why the counted cash differs from the expected cash (empty = none or old server).
  final String cashDiffReason;

  bool get isOpen => status == 'open';
  bool get isClosed => status == 'closed';
  bool get isPending => isClosed && handoverStatus == 'pending';
  bool get isAccepted => handoverStatus == 'accepted';
  int get revenue => cashSales + cardSales + debtSales;

  factory ShiftView.fromJson(Map<String, dynamic> j) => ShiftView(
    id: _s(j['id']),
    shiftNumber: _i(j['shift_number']),
    cashierName: _s(j['cashier_name']),
    openedAt: _t(j['opened_at']),
    closedAt: _t(j['closed_at']),
    openingCash: _i(j['opening_cash']),
    expectedCash: _i(j['expected_cash']),
    actualCash: _i(j['actual_cash']),
    cashDiff: _i(j['cash_diff']),
    cashSales: _i(j['total_cash_sales']),
    cardSales: _i(j['total_card_sales']),
    debtSales: _i(j['total_debt_sales']),
    refunds: _i(j['total_refunds']),
    salesCount: _i(j['total_sales_count']),
    netProfit: _i(j['net_profit']),
    status: _s(j['status']).isEmpty ? 'closed' : _s(j['status']),
    kassaNo: _i(j['kassa_no']),
    closedBy: _s(j['closed_by']),
    closeKind: _s(j['close_kind']).isEmpty ? 'normal' : _s(j['close_kind']),
    counted: _b(j['counted'], def: true),
    handoverStatus: _s(j['handover_status']).isEmpty
        ? 'none'
        : _s(j['handover_status']),
    handoverCash: _iN(j['handover_cash']),
    handoverAt: _t(j['handover_at']),
    handoverBy: _s(j['handover_by']),
    isForgotten: _b(j['is_forgotten']),
    attention: [
      if (j['attention'] is List)
        for (final a in j['attention'] as List)
          if (a is String) a,
    ],
    cashOps: [for (final o in _l(j['cash_ops'])) CashOp.fromJson(o)],
    cashDiffReason: _s(j['cash_diff_reason']).trim(),
  );
}

class ShiftsSummary {
  const ShiftsSummary({
    required this.pendingHandover,
    required this.forgottenOpen,
    required this.bigDiff,
    required this.uncounted,
    required this.bigDiffThreshold,
  });
  final int pendingHandover;
  final int forgottenOpen;
  final int bigDiff;
  final int uncounted;
  final int bigDiffThreshold;

  bool get isQuiet =>
      pendingHandover == 0 && forgottenOpen == 0 && bigDiff == 0;

  factory ShiftsSummary.fromJson(Map<String, dynamic> j) => ShiftsSummary(
    pendingHandover: _i(j['pending_handover']),
    forgottenOpen: _i(j['forgotten_open']),
    bigDiff: _i(j['big_diff']),
    uncounted: _i(j['uncounted']),
    bigDiffThreshold: j['big_diff_threshold'] is num
        ? _i(j['big_diff_threshold'])
        : 10000,
  );
}

class ShiftsPage {
  const ShiftsPage({required this.shifts, required this.nextCursor});
  final List<ShiftView> shifts;
  final String? nextCursor;
}

/// One kassa's share of today (`by_kassa` of `GET /api/v1/reports/today`).
class KassaToday {
  const KassaToday({
    required this.kassaNo,
    required this.receipts,
    required this.salesTotal,
    required this.refunds,
    required this.profit,
    required this.cashTotal,
    required this.cardTotal,
    required this.nasiyaTotal,
  });
  final int kassaNo;
  final int receipts;
  final int salesTotal;
  final int refunds;
  final int profit;
  final int cashTotal;
  final int cardTotal;
  final int nasiyaTotal;

  factory KassaToday.fromJson(Map<String, dynamic> j) => KassaToday(
    kassaNo: _i(j['kassa_no']),
    receipts: _i(j['receipts']),
    salesTotal: _i(j['sales_total']),
    refunds: _i(j['refunds']),
    profit: _i(j['profit']),
    cashTotal: _i(j['cash_total']),
    cardTotal: _i(j['card_total']),
    nasiyaTotal: _i(j['nasiya_total']),
  );
}

/// `GET /api/v1/reports/today`: the server's own figures for the Tashkent calendar day.
class TodayReport {
  const TodayReport({
    required this.date,
    required this.timezone,
    required this.salesTotal,
    required this.receipts,
    required this.refunds,
    required this.refundCount,
    required this.netTotal,
    required this.profit,
    required this.costMissingLines,
    required this.cashTotal,
    required this.cardTotal,
    required this.nasiyaTotal,
    required this.byKassa,
  });
  final String date;
  final String timezone;
  final int salesTotal;
  final int receipts;

  /// Positive amount refunded today.
  final int refunds;
  final int refundCount;
  final int netTotal;
  final int profit;

  /// Sold lines whose purchase cost is unknown (the profit ignores them).
  final int costMissingLines;
  final int cashTotal;
  final int cardTotal;
  final int nasiyaTotal;
  final List<KassaToday> byKassa;

  /// Null when [j] is not a report (no `sales_total`), so the caller falls back.
  static TodayReport? tryParse(Map<String, dynamic> j) {
    if (j['sales_total'] is! num) return null;
    return TodayReport(
      date: _s(j['date']),
      timezone: _s(j['timezone']),
      salesTotal: _i(j['sales_total']),
      receipts: _i(j['receipts']),
      refunds: _i(j['refunds']),
      refundCount: _i(j['refund_count']),
      netTotal: _i(j['net_total']),
      profit: _i(j['profit']),
      costMissingLines: _i(j['cost_missing_lines']),
      cashTotal: _i(j['cash_total']),
      cardTotal: _i(j['card_total']),
      nasiyaTotal: _i(j['nasiya_total']),
      byKassa: [for (final k in _l(j['by_kassa'])) KassaToday.fromJson(k)],
    );
  }
}

// ---------------------------------------------------------------- requests

Map<String, String> _headers(String token, String deviceId) => {
  'Accept': 'application/json',
  'X-Device-ID': deviceId,
  if (token.trim().isNotEmpty) 'Authorization': 'Bearer ${token.trim()}',
};

String _base(String baseUrl) => baseUrl.trim().replaceAll(RegExp(r'/+$'), '');

String _errorText(String body) {
  try {
    final j = jsonDecode(body);
    if (j is Map) {
      final e = j['message'] ?? j['error'];
      if (e is String) return e;
    }
  } on Object {
    // not JSON
  }
  return '';
}

/// Server text is shown only when it reads like a sentence (not a machine code such as `not_pending`).
String _sentence(String body) {
  final t = _errorText(body).trim();
  return t.contains(' ') ? t : '';
}

ShiftsResult<T> _failure<T>(http.Response r) {
  switch (r.statusCode) {
    case 400:
      return ShiftsResult.fail(
        ShiftsError.badRequest,
        detail: _sentence(r.body),
      );
    case 401:
      return ShiftsResult.fail(
        isSessionRevokedBody(r.body)
            ? ShiftsError.sessionRevoked
            : ShiftsError.unauthorized,
      );
    case 403:
      return const ShiftsResult.fail(ShiftsError.unauthorized);
    case 404:
      return const ShiftsResult.fail(ShiftsError.notFound);
    case 409:
      return ShiftsResult.fail(ShiftsError.conflict, detail: _sentence(r.body));
    case 429:
      return const ShiftsResult.fail(ShiftsError.rateLimited);
    case 501:
      return const ShiftsResult.fail(ShiftsError.notAvailable);
    default:
      return const ShiftsResult.fail(ShiftsError.server);
  }
}

Future<ShiftsResult<T>> _send<T>({
  required Future<http.Response> Function() call,
  required T? Function(Map<String, dynamic> body) parse,
  Duration timeout = const Duration(seconds: 30),
}) async {
  try {
    final resp = await call().timeout(timeout);
    if (resp.statusCode != 200) return _failure<T>(resp);
    final body = jsonDecode(utf8.decode(resp.bodyBytes));
    if (body is! Map) {
      return const ShiftsResult.fail(ShiftsError.badResponse);
    }
    final v = parse(body.cast<String, dynamic>());
    if (v == null) return const ShiftsResult.fail(ShiftsError.badResponse);
    return ShiftsResult.ok(v);
  } on TimeoutException {
    return const ShiftsResult.fail(ShiftsError.timeout);
  } on SocketException {
    return const ShiftsResult.fail(ShiftsError.network);
  } on http.ClientException {
    return const ShiftsResult.fail(ShiftsError.network);
  } on FormatException {
    return const ShiftsResult.fail(ShiftsError.badResponse);
  }
}

Uri _uri(String baseUrl, String path, [Map<String, String> q = const {}]) =>
    Uri.parse('${_base(baseUrl)}$path')
        .replace(queryParameters: q.isEmpty ? null : q);

/// `GET /api/v1/shifts`. [status]: open | closed | pending | forgotten | attention (null = all).
Future<ShiftsResult<ShiftsPage>> fetchShiftsRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  String? status,
  String? cashier,
  int? kassaNo,
  int limit = 50,
  String? cursor,
}) {
  return _send<ShiftsPage>(
    call: () => client.get(
      _uri(baseUrl, '/api/v1/shifts', {
        'status': ?status,
        if (cashier != null && cashier.trim().isNotEmpty)
          'cashier': cashier.trim(),
        if (kassaNo != null) 'kassa_no': '$kassaNo',
        'limit': '$limit',
        if (cursor != null && cursor.isNotEmpty) 'cursor': cursor,
      }),
      headers: _headers(token, deviceId),
    ),
    parse: (b) {
      final nc = b['next_cursor'];
      return ShiftsPage(
        shifts: [for (final x in _l(b['shifts'])) ShiftView.fromJson(x)],
        nextCursor: nc is String && nc.isNotEmpty ? nc : null,
      );
    },
  );
}

/// `GET /api/v1/shifts/summary`.
Future<ShiftsResult<ShiftsSummary>> fetchShiftsSummaryRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
}) {
  return _send<ShiftsSummary>(
    call: () => client.get(
      _uri(baseUrl, '/api/v1/shifts/summary'),
      headers: _headers(token, deviceId),
    ),
    parse: ShiftsSummary.fromJson,
  );
}

/// `GET /api/v1/shifts/{id}` (the shift plus `cash_ops`).
Future<ShiftsResult<ShiftView>> fetchShiftDetailRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String shiftId,
}) {
  return _send<ShiftView>(
    call: () => client.get(
      _uri(baseUrl, '/api/v1/shifts/${Uri.encodeComponent(shiftId)}'),
      headers: _headers(token, deviceId),
    ),
    // Tolerate both a bare ShiftView and one wrapped in {"shift":{...}}.
    parse: (b) => ShiftView.fromJson(
      b['shift'] is Map && !b.containsKey('id') ? _m(b['shift']) : b,
    ),
  );
}

/// `POST /api/v1/shifts/{id}/accept` with `{"received_cash": n}`. 409 = not closed+pending.
Future<ShiftsResult<ShiftView>> acceptHandoverRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String shiftId,
  required int receivedCash,
}) async {
  return _send<ShiftView>(
    call: () => client.post(
      _uri(baseUrl, '/api/v1/shifts/${Uri.encodeComponent(shiftId)}/accept'),
      headers: {
        ..._headers(token, deviceId),
        'Content-Type': 'application/json',
      },
      body: jsonEncode({'received_cash': receivedCash}),
    ),
    parse: (b) => ShiftView.fromJson(
      b['shift'] is Map && !b.containsKey('id') ? _m(b['shift']) : b,
    ),
  );
}

/// `GET /api/v1/reports/today`. 404 / 501 (old server) come back as a failure; the caller then falls back
/// to the shifts-based approximation.
Future<ShiftsResult<TodayReport>> fetchTodayReportRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
}) {
  return _send<TodayReport>(
    call: () => client.get(
      _uri(baseUrl, '/api/v1/reports/today'),
      headers: _headers(token, deviceId),
    ),
    parse: TodayReport.tryParse,
  );
}

/// What the Smenalar screens need. The app controller implements it; widget tests use a fake.
abstract class ShiftsSource {
  Future<ShiftsResult<ShiftsPage>> fetchShifts({
    String? status,
    String? cursor,
  });
  Future<ShiftsResult<ShiftsSummary>> fetchShiftsSummary();
  Future<ShiftsResult<ShiftView>> fetchShiftDetail(String id);
  Future<ShiftsResult<ShiftView>> acceptHandover(String id, int receivedCash);
}
