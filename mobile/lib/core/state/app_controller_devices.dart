// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

/// Device identity, QR link/login approval and connected-devices (sessions) operations.
extension AppControllerDevices on AppController {
  /// Friendly device name ("Samsung SM-A155F"), resolved once.
  Future<String> ensureDeviceName() async {
    if (deviceName.isEmpty) deviceName = await resolveDeviceName();
    return deviceName;
  }

  /// This phone can approve a POS login only when it is signed in to a shop.
  bool get canApproveLogin => shopActivated && syncToken.trim().isNotEmpty;

  /// Server used for authenticated device calls (the shop's cloud server).
  String get _authBase => cloudUrl.isNotEmpty ? cloudUrl : kDefaultLoginBaseUrl;

  /// Claims a `baribiz://link` code. Never activates anything by itself: the caller confirms and then
  /// activates through [activateShopFromLogin] (same guards as the QR pairing).
  Future<DeviceApiResult<LoginShop>> claimLink(QrAction action) async {
    final name = await ensureDeviceName();
    return claimLinkCode(
      client: _httpClient,
      baseUrl: action.serverUrl ?? kDefaultLoginBaseUrl,
      code: action.code,
      deviceId: deviceId,
      deviceName: name,
    );
  }

  /// Drops a session minted by a claim the user then declined (best effort).
  Future<void> discardClaimedShop(LoginShop shop) async {
    await logoutRequest(
      client: _httpClient,
      baseUrl: shop.syncUrl,
      token: shop.syncToken,
    );
  }

  Future<DeviceApiResult<T>> _watchRevoked<T>(
    Future<DeviceApiResult<T>> call,
  ) async {
    final r = await call;
    if (r.error == DeviceApiError.sessionRevoked) await handleSessionRevoked();
    return r;
  }

  Future<DeviceApiResult<QrRequestInfo>> loadQrRequest(String code) =>
      _watchRevoked(
        fetchQrInfo(
          client: _httpClient,
          baseUrl: _authBase,
          token: syncToken,
          code: code,
        ),
      );

  Future<DeviceApiResult<String>> answerQr(
    String code, {
    required bool approve,
    String? match,
  }) => _watchRevoked(
    answerQrRequest(
      client: _httpClient,
      baseUrl: _authBase,
      token: syncToken,
      code: code,
      approve: approve,
      match: match,
    ),
  );

  Future<DeviceApiResult<List<DeviceSession>>> loadSessions() => _watchRevoked(
    fetchSessions(client: _httpClient, baseUrl: _authBase, token: syncToken),
  );

  Future<DeviceApiResult<bool>> revokeSession(String id) => _watchRevoked(
    revokeSessionById(
      client: _httpClient,
      baseUrl: _authBase,
      token: syncToken,
      id: id,
    ),
  );

  Future<DeviceApiResult<bool>> revokeOthers() => _watchRevoked(
    revokeOtherSessions(
      client: _httpClient,
      baseUrl: _authBase,
      token: syncToken,
    ),
  );

  /// "Chiqish": revokes this device's session on the server (best effort), then clears the credentials
  /// and everything cached about the shop (catalog with cost prices, history, count draft).
  /// Unsent outbox events stay queued, tied to the server shop id: signing in to the same shop again
  /// sends them, signing in to another shop goes through the queue_decision guard.
  Future<void> logoutThisDevice() async {
    if (syncToken.trim().isNotEmpty) {
      await logoutRequest(
        client: _httpClient,
        baseUrl: _authBase,
        token: syncToken,
      );
    }
    await _clearShopCredentials(null);
  }

  /// 401 `session_revoked`: this device was disconnected remotely.
  Future<void> handleSessionRevoked() async {
    if (!shopActivated && syncToken.isEmpty) return;
    await _clearShopCredentials(kSessionRevokedMessage);
  }

  Future<void> _clearShopCredentials(String? notice) async {
    await updateSettings(
      newServerUrl: '',
      newSyncToken: '',
      newAuditorName: auditorName,
    );
    await _wipeShopData();
    isOnline = false;
    activeRoute = SyncRoute.none;
    lastError = null;
    await switchAccountToLogin();
    loginNotice = notice;
    notifyListeners();
  }
}
