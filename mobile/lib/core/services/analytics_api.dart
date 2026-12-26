import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:http/http.dart' as http;

import 'sync_logic.dart';

/// Product analytics ("Tahlil") client. Read-only: nothing here changes data. All numbers come from the server;
/// the phone only formats them. Fields are parsed tolerantly (a missing field never crashes the screen).

enum AnalyticsError {
  planRequired,
  unauthorized,
  sessionRevoked,
  rateLimited,
  notAvailable,
  notFound,
  badRequest,
  timeout,
  network,
  server,
  badResponse,
}

String analyticsErrorMessage(AnalyticsError e) {
  switch (e) {
    case AnalyticsError.planRequired:
      return "Tahlil joriy tarifda mavjud emas. Tarifni yangilang";
    case AnalyticsError.unauthorized:
      return "Ruxsat yo'q. Qurilmani qayta ulang";
    case AnalyticsError.sessionRevoked:
      return kSessionRevokedMessage;
    case AnalyticsError.rateLimited:
      return "Juda ko'p so'rov. Birozdan keyin qayta urinib ko'ring";
    case AnalyticsError.notAvailable:
      return "Tahlil bu serverda hali yoqilmagan";
    case AnalyticsError.notFound:
      return "Tovar topilmadi";
    case AnalyticsError.badRequest:
      return "So'rov noto'g'ri";
    case AnalyticsError.timeout:
      return "Javob kechikdi. Qayta urinib ko'ring";
    case AnalyticsError.network:
      return "Internet yo'q yoki server bilan aloqa uzildi";
    case AnalyticsError.server:
      return "Serverda xatolik. Birozdan keyin qayta urinib ko'ring";
    case AnalyticsError.badResponse:
      return "Server noto'g'ri javob berdi";
  }
}

class AnalyticsResult<T> {
  const AnalyticsResult.ok(this.value) : error = null;
  const AnalyticsResult.fail(this.error) : value = null;
  final T? value;
  final AnalyticsError? error;
  bool get ok => error == null;
  String get message => analyticsErrorMessage(error!);
}

// ---------------------------------------------------------------- parsing helpers

double? _d(Object? v) => v is num ? v.toDouble() : null;
int _i(Object? v) => v is num ? v.round() : 0;
int? _iN(Object? v) => v is num ? v.round() : null;
String _s(Object? v) => v is String ? v : '';
Map<String, dynamic> _m(Object? v) =>
    v is Map ? v.cast<String, dynamic>() : const {};
List<Map<String, dynamic>> _l(Object? v) => v is List
    ? [
        for (final e in v)
          if (e is Map) e.cast<String, dynamic>(),
      ]
    : const [];

class NumRange {
  const NumRange(this.low, this.high);
  final double low;
  final double high;
  static NumRange? parse(Object? v) {
    final m = _m(v);
    final lo = _d(m['low']);
    final hi = _d(m['high']);
    if (lo == null || hi == null) return null;
    return NumRange(lo, hi);
  }
}

class WhatIf {
  const WhatIf({
    required this.status,
    required this.reason,
    required this.confidence,
    required this.source,
    required this.currentPrice,
    required this.newPrice,
    required this.unit,
    required this.unitsPerDay,
    required this.unitsPerDayNow,
    required this.revenuePerDay,
    required this.revenuePerDayNow,
    required this.profitPerDay,
    required this.profitPerDayNow,
    required this.profitChange,
    required this.assumptions,
  });

  final String status; // ok | insufficient_data | out_of_range | invalid
  final String reason;
  final String confidence;
  final String source; // own_history | category_prior
  final int currentPrice;
  final int newPrice;
  final String unit;
  final NumRange? unitsPerDay;
  final double unitsPerDayNow;
  final NumRange? revenuePerDay;
  final int revenuePerDayNow;
  final NumRange? profitPerDay;
  final int profitPerDayNow;
  final NumRange? profitChange;
  final List<String> assumptions;

  bool get isOk => status == 'ok';

  static WhatIf? fromJson(Object? v) {
    if (v is! Map) return null;
    final j = v.cast<String, dynamic>();
    if (!j.containsKey('status')) return null;
    return WhatIf(
      status: _s(j['status']),
      reason: _s(j['reason']),
      confidence: _s(j['confidence']),
      source: _s(j['source']),
      currentPrice: _i(j['current_price']),
      newPrice: _i(j['new_price']),
      unit: _s(j['unit']),
      unitsPerDay: NumRange.parse(j['units_per_day']),
      unitsPerDayNow: _d(j['units_per_day_now']) ?? 0,
      revenuePerDay: NumRange.parse(j['revenue_per_day']),
      revenuePerDayNow: _i(j['revenue_per_day_now']),
      profitPerDay: NumRange.parse(j['profit_per_day']),
      profitPerDayNow: _i(j['profit_per_day_now']),
      profitChange: NumRange.parse(j['profit_change_per_day']),
      assumptions: [for (final a in (j['assumptions'] as List? ?? const [])) '$a'],
    );
  }
}

class ExpiryRisk {
  const ExpiryRisk({
    required this.risk,
    required this.shelfClass,
    required this.shelfLifeDays,
    required this.oldestAgeDays,
    required this.unitsAtRisk,
    required this.atRiskPct,
    required this.assumptions,
  });
  final String risk; // none | watch | high
  final String shelfClass;
  final double shelfLifeDays;
  final int oldestAgeDays;
  final double unitsAtRisk;
  final double atRiskPct;
  final List<String> assumptions;

  static ExpiryRisk? fromJson(Object? v) {
    if (v is! Map) return null;
    final j = v.cast<String, dynamic>();
    return ExpiryRisk(
      risk: _s(j['risk']),
      shelfClass: _s(j['class']),
      shelfLifeDays: _d(j['shelf_life_days']) ?? 0,
      oldestAgeDays: _i(j['oldest_age_days']),
      unitsAtRisk: _d(j['units_at_risk']) ?? 0,
      atRiskPct: _d(j['at_risk_pct']) ?? 0,
      assumptions: [for (final a in (j['assumptions'] as List? ?? const [])) '$a'],
    );
  }
}

class PromoBand {
  const PromoBand({
    required this.reason,
    required this.discountLow,
    required this.discountHigh,
    required this.priceAtLow,
    required this.priceAtHigh,
    required this.marginAtHigh,
    required this.capitalAtCost,
    required this.whatifLow,
    required this.whatifHigh,
  });
  final String reason; // long_cover_healthy_margin | expiry_risk
  final double discountLow;
  final double discountHigh;
  final int priceAtLow;
  final int priceAtHigh;
  final double marginAtHigh;
  final int capitalAtCost;
  final WhatIf? whatifLow;
  final WhatIf? whatifHigh;

  static PromoBand? fromJson(Object? v) {
    if (v is! Map) return null;
    final j = v.cast<String, dynamic>();
    return PromoBand(
      reason: _s(j['reason']),
      discountLow: _d(j['discount_pct_low']) ?? 0,
      discountHigh: _d(j['discount_pct_high']) ?? 0,
      priceAtLow: _i(j['price_at_low_discount']),
      priceAtHigh: _i(j['price_at_high_discount']),
      marginAtHigh: _d(j['margin_pct_at_high_discount']) ?? 0,
      capitalAtCost: _i(j['capital_at_cost']),
      whatifLow: WhatIf.fromJson(j['whatif_low_discount']),
      whatifHigh: WhatIf.fromJson(j['whatif_high_discount']),
    );
  }
}

class ProductAnalysis {
  const ProductAnalysis({
    required this.id,
    required this.name,
    required this.category,
    required this.unit,
    required this.status,
    required this.confidence,
    required this.availableDays,
    required this.saleDays,
    required this.stockoutDays,
    required this.velocityPerDay,
    required this.trend,
    required this.trendChangePct,
    required this.weekdayIndex,
    required this.stock,
    required this.daysOfCover,
    required this.ownCycleDays,
    required this.daysSinceLastSale,
    required this.revenue,
    required this.profit,
    required this.marginPct,
    required this.salePrice,
    required this.costPrice,
    required this.stockValueCost,
    required this.abc,
    required this.xyz,
    required this.expiry,
    required this.promo,
    required this.dataGaps,
  });

  final String id;
  final String name;
  final String category;
  final String unit; // dona | kg
  final String status;
  final String confidence;
  final int availableDays;
  final int saleDays;
  final int stockoutDays;
  final double velocityPerDay;
  final String trend; // up | down | flat | unknown
  final double? trendChangePct;
  final List<double> weekdayIndex; // Sunday first, empty when unavailable
  final double stock;
  final double? daysOfCover;
  final double? ownCycleDays;
  final int? daysSinceLastSale;
  final int revenue;
  final int profit;
  final double? marginPct;
  final int salePrice;
  final int costPrice;
  final int stockValueCost;
  final String abc;
  final String xyz;
  final ExpiryRisk? expiry;
  final PromoBand? promo;
  final List<String> dataGaps;

  bool get hasEnoughData => status != 'insufficient_data';

  static ProductAnalysis fromJson(Map<String, dynamic> j) => ProductAnalysis(
    id: _s(j['product_id']),
    name: _s(j['name']),
    category: _s(j['category']),
    unit: _s(j['unit']).isEmpty ? 'dona' : _s(j['unit']),
    status: _s(j['status']),
    confidence: _s(j['confidence']),
    availableDays: _i(j['available_days']),
    saleDays: _i(j['sale_days']),
    stockoutDays: _i(j['stockout_days']),
    velocityPerDay: _d(j['velocity_per_day']) ?? 0,
    trend: _s(j['trend']),
    trendChangePct: _d(j['trend_change_pct']),
    weekdayIndex: [
      for (final x in (j['weekday_index'] as List? ?? const []))
        if (x is num) x.toDouble(),
    ],
    stock: _d(j['stock']) ?? 0,
    daysOfCover: _d(j['days_of_cover']),
    ownCycleDays: _d(j['own_cycle_days']),
    daysSinceLastSale: _iN(j['days_since_last_sale']),
    revenue: _i(j['revenue']),
    profit: _i(j['profit']),
    marginPct: _d(j['margin_pct']),
    salePrice: _i(j['sale_price']),
    costPrice: _i(j['cost_price']),
    stockValueCost: _i(j['stock_value_cost']),
    abc: _s(j['abc']),
    xyz: _s(j['xyz']),
    expiry: ExpiryRisk.fromJson(j['expiry']),
    promo: PromoBand.fromJson(j['promo']),
    dataGaps: [for (final g in (j['data_gaps'] as List? ?? const [])) '$g'],
  );
}

class AnalyticsInsight {
  const AnalyticsInsight({
    required this.type,
    required this.productId,
    required this.productName,
    required this.severity,
    required this.confidence,
    required this.title,
    required this.action,
    required this.impactUzs,
  });
  final String type;
  final String productId;
  final String productName;
  final String severity; // info | warning | critical
  final String confidence;
  final String title;
  final String action;
  final int impactUzs;

  static AnalyticsInsight fromJson(Map<String, dynamic> j) => AnalyticsInsight(
    type: _s(j['type']),
    productId: _s(j['product_id']),
    productName: _s(j['product_name']),
    severity: _s(j['severity']),
    confidence: _s(j['confidence']),
    title: _s(j['title']),
    action: _s(j['action']),
    impactUzs: _i(j['impact_uzs']),
  );
}

class AnalyticsSummary {
  const AnalyticsSummary({
    required this.products,
    required this.byStatus,
    required this.revenue,
    required this.profit,
    required this.deadStockCapital,
  });
  final int products;
  final Map<String, int> byStatus;
  final int revenue;
  final int profit;
  final int deadStockCapital;

  static const empty = AnalyticsSummary(
    products: 0,
    byStatus: {},
    revenue: 0,
    profit: 0,
    deadStockCapital: 0,
  );

  static AnalyticsSummary fromJson(Object? v) {
    final j = _m(v);
    return AnalyticsSummary(
      products: _i(j['products']),
      byStatus: {
        for (final e in _m(j['by_status']).entries) e.key: _i(e.value),
      },
      revenue: _i(j['revenue']),
      profit: _i(j['profit']),
      deadStockCapital: _i(j['dead_stock_capital']),
    );
  }
}

class NarrativeAction {
  const NarrativeAction(this.priority, this.productName, this.text);
  final int priority;
  final String productName;
  final String text;
}

class AnalyticsNarrative {
  const AnalyticsNarrative({
    required this.source,
    required this.aiStatus,
    required this.summary,
    required this.actions,
  });
  final String source; // ai | template
  final String aiStatus;
  final String summary;
  final List<NarrativeAction> actions;
  bool get isAi => source == 'ai';

  static AnalyticsNarrative? fromJson(Object? v) {
    if (v is! Map) return null;
    final j = v.cast<String, dynamic>();
    return AnalyticsNarrative(
      source: _s(j['source']),
      aiStatus: _s(j['ai_status']),
      summary: _s(j['summary']),
      actions: [
        for (final a in _l(j['actions']))
          NarrativeAction(_i(a['priority']), _s(a['product_name']), _s(a['text'])),
      ],
    );
  }
}

class InsightsPage {
  const InsightsPage({
    required this.windowDays,
    required this.total,
    required this.insights,
    required this.summary,
    required this.narrative,
  });
  final int windowDays;
  final int total;
  final List<AnalyticsInsight> insights;
  final AnalyticsSummary summary;
  final AnalyticsNarrative? narrative;
}

class ProductsPage {
  const ProductsPage({
    required this.windowDays,
    required this.total,
    required this.items,
  });
  final int windowDays;
  final int total;
  final List<ProductAnalysis> items;
}

class ProductDetail {
  const ProductDetail({required this.product, required this.insights});
  final ProductAnalysis product;
  final List<AnalyticsInsight> insights;
}

// ---------------------------------------------------------------- requests

Map<String, String> _headers(String token, String deviceId) => {
  'Accept': 'application/json',
  'X-Device-ID': deviceId,
  if (token.trim().isNotEmpty) 'Authorization': 'Bearer ${token.trim()}',
};

String _base(String baseUrl) => baseUrl.trim().replaceAll(RegExp(r'/+$'), '');

String? _errorCode(String body) {
  try {
    final j = jsonDecode(body);
    return j is Map ? j['error']?.toString() : null;
  } on Object {
    return null;
  }
}

AnalyticsResult<T> _failure<T>(http.Response r) {
  switch (r.statusCode) {
    case 400:
      return const AnalyticsResult.fail(AnalyticsError.badRequest);
    case 401:
      return AnalyticsResult.fail(
        isSessionRevokedBody(r.body)
            ? AnalyticsError.sessionRevoked
            : AnalyticsError.unauthorized,
      );
    case 403:
      return AnalyticsResult.fail(
        _errorCode(r.body) == 'plan_required'
            ? AnalyticsError.planRequired
            : AnalyticsError.unauthorized,
      );
    case 404:
      return const AnalyticsResult.fail(AnalyticsError.notFound);
    case 429:
      return const AnalyticsResult.fail(AnalyticsError.rateLimited);
    case 501:
      return const AnalyticsResult.fail(AnalyticsError.notAvailable);
    default:
      return const AnalyticsResult.fail(AnalyticsError.server);
  }
}

Future<AnalyticsResult<T>> _get<T>({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String path,
  required Map<String, String> query,
  required T? Function(Map<String, dynamic> body) parse,
  Duration timeout = const Duration(seconds: 30),
}) async {
  try {
    final uri = Uri.parse(
      '${_base(baseUrl)}$path',
    ).replace(queryParameters: query.isEmpty ? null : query);
    final resp = await client
        .get(uri, headers: _headers(token, deviceId))
        .timeout(timeout);
    if (resp.statusCode != 200) return _failure<T>(resp);
    final body = jsonDecode(utf8.decode(resp.bodyBytes));
    if (body is! Map) return const AnalyticsResult.fail(AnalyticsError.badResponse);
    final v = parse(body.cast<String, dynamic>());
    if (v == null) return const AnalyticsResult.fail(AnalyticsError.badResponse);
    return AnalyticsResult.ok(v);
  } on TimeoutException {
    return const AnalyticsResult.fail(AnalyticsError.timeout);
  } on SocketException {
    return const AnalyticsResult.fail(AnalyticsError.network);
  } on http.ClientException {
    return const AnalyticsResult.fail(AnalyticsError.network);
  } on FormatException {
    return const AnalyticsResult.fail(AnalyticsError.badResponse);
  }
}

/// `GET /api/v1/analytics/insights`. [ai] asks for the AI-written narrative (counts against the AI text quota).
Future<AnalyticsResult<InsightsPage>> fetchInsightsRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  int window = 90,
  int limit = 50,
  bool ai = false,
}) {
  return _get<InsightsPage>(
    client: client,
    baseUrl: baseUrl,
    token: token,
    deviceId: deviceId,
    path: '/api/v1/analytics/insights',
    query: {'window': '$window', 'limit': '$limit', 'ai': ai ? '1' : '0'},
    // The AI call may classify product names first: give it more time.
    timeout: Duration(seconds: ai ? 75 : 30),
    parse: (b) => InsightsPage(
      windowDays: _i(b['window_days']),
      total: _i(b['total']),
      insights: [for (final x in _l(b['insights'])) AnalyticsInsight.fromJson(x)],
      summary: AnalyticsSummary.fromJson(b['summary']),
      narrative: AnalyticsNarrative.fromJson(b['narrative']),
    ),
  );
}

/// `GET /api/v1/analytics/products`.
Future<AnalyticsResult<ProductsPage>> fetchAnalyticsProductsRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  int window = 90,
  String sort = 'profit',
  String? order,
  List<String> statuses = const [],
  String query = '',
  int limit = 50,
  int offset = 0,
}) {
  return _get<ProductsPage>(
    client: client,
    baseUrl: baseUrl,
    token: token,
    deviceId: deviceId,
    path: '/api/v1/analytics/products',
    query: {
      'window': '$window',
      'sort': sort,
      'order': ?order,
      if (statuses.isNotEmpty) 'status': statuses.join(','),
      if (query.trim().isNotEmpty) 'q': query.trim(),
      'limit': '$limit',
      'offset': '$offset',
    },
    parse: (b) => ProductsPage(
      windowDays: _i(b['window_days']),
      total: _i(b['total']),
      items: [for (final x in _l(b['items'])) ProductAnalysis.fromJson(x)],
    ),
  );
}

/// `GET /api/v1/analytics/products/{id}`.
Future<AnalyticsResult<ProductDetail>> fetchProductDetailRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String productId,
  int window = 90,
}) {
  return _get<ProductDetail>(
    client: client,
    baseUrl: baseUrl,
    token: token,
    deviceId: deviceId,
    path: '/api/v1/analytics/products/${Uri.encodeComponent(productId)}',
    query: {'window': '$window'},
    parse: (b) {
      final p = b['product'];
      if (p is! Map) return null;
      return ProductDetail(
        product: ProductAnalysis.fromJson(p.cast<String, dynamic>()),
        insights: [for (final x in _l(b['insights'])) AnalyticsInsight.fromJson(x)],
      );
    },
  );
}

/// `GET /api/v1/analytics/whatif`. Always 200 for a known product: read [WhatIf.status].
Future<AnalyticsResult<WhatIf>> fetchWhatIfRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required String productId,
  required int price,
  int window = 90,
}) {
  return _get<WhatIf>(
    client: client,
    baseUrl: baseUrl,
    token: token,
    deviceId: deviceId,
    path: '/api/v1/analytics/whatif',
    query: {'product_id': productId, 'price': '$price', 'window': '$window'},
    parse: WhatIf.fromJson,
  );
}
