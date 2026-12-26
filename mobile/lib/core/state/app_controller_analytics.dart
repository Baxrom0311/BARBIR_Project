// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

/// Product analytics ("Tahlil") calls. Read-only; a revoked session is handled like everywhere else.
extension AppControllerAnalytics on AppController {
  Future<AnalyticsResult<T>> _anWatch<T>(Future<AnalyticsResult<T>> call) async {
    final r = await call;
    if (r.error == AnalyticsError.sessionRevoked) await handleSessionRevoked();
    return r;
  }

  Future<AnalyticsResult<InsightsPage>> fetchInsights({
    int window = 90,
    bool ai = false,
  }) => _anWatch(
    fetchInsightsRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
      window: window,
      ai: ai,
    ),
  );

  Future<AnalyticsResult<ProductsPage>> fetchAnalyticsProducts({
    int window = 90,
    String sort = 'profit',
    String? order,
    List<String> statuses = const [],
    String query = '',
    int offset = 0,
  }) => _anWatch(
    fetchAnalyticsProductsRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
      window: window,
      sort: sort,
      order: order,
      statuses: statuses,
      query: query,
      offset: offset,
    ),
  );

  Future<AnalyticsResult<ProductDetail>> fetchProductDetail(
    String productId, {
    int window = 90,
  }) => _anWatch(
    fetchProductDetailRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
      productId: productId,
      window: window,
    ),
  );

  Future<AnalyticsResult<WhatIf>> fetchWhatIf(
    String productId,
    int price, {
    int window = 90,
  }) => _anWatch(
    fetchWhatIfRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
      productId: productId,
      price: price,
      window: window,
    ),
  );
}
