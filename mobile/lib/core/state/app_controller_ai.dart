// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

/// AI receipt intake calls (cloud server, shop token). Nothing here touches stock.
extension AppControllerAi on AppController {
  String get _aiBase => cloudUrl.isNotEmpty ? cloudUrl : kDefaultLoginBaseUrl;

  Future<AiResult<T>> _aiWatch<T>(Future<AiResult<T>> call) async {
    final r = await call;
    if (r.error == AiError.sessionRevoked) await handleSessionRevoked();
    return r;
  }

  String get _aiConsentKey => 'baribiz_ai_consent_$currentShopId';

  /// Stored consent for the current shop, or null when none / outdated version.
  ({String version, DateTime at})? get aiConsent {
    final raw = _prefs?.getString(_aiConsentKey);
    if (raw == null) return null;
    try {
      final j = jsonDecode(raw);
      if (j is! Map) return null;
      final v = j['version']?.toString() ?? '';
      final at = DateTime.tryParse(j['at']?.toString() ?? '');
      if (v.isEmpty || at == null) return null;
      return (version: v, at: at);
    } on Object {
      return null;
    }
  }

  /// True only when consent was given for the current [kAiConsentVersion].
  bool get hasAiConsent => aiConsent?.version == kAiConsentVersion;

  Future<void> grantAiConsent() async {
    await _prefs?.setString(
      _aiConsentKey,
      jsonEncode({
        'version': kAiConsentVersion,
        'at': DateTime.now().toUtc().toIso8601String(),
      }),
    );
    notifyListeners();
  }

  Future<void> revokeAiConsent() async {
    await _prefs?.remove(_aiConsentKey);
    notifyListeners();
  }

  Future<AiResult<ReceiptDraft>> scanReceipt(List<AiImage> images) async {
    final r = await _aiWatch(
      scanReceiptRequest(
        client: _httpClient,
        baseUrl: _aiBase,
        token: syncToken,
        deviceId: deviceId,
        images: images,
        products: stockTrackedProducts(products),
        consent: hasAiConsent ? kAiConsentVersion : null,
      ),
    );
    // Server says consent is missing: forget ours so the dialog shows again.
    if (r.error == AiError.consentRequired && aiConsent != null) {
      await revokeAiConsent();
    }
    return r;
  }

  Future<AiResult<AiUsage>> fetchAiUsage() => _aiWatch(
    fetchAiUsageRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
    ),
  );
}
