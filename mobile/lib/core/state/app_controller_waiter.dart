// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

const _kWaiterName = 'baribiz_waiter_name';

/// Waiter app ("Ofitsiant rejimi") wiring. The cafe API lives only on the kassa's Wi-Fi server, so the
/// waiter always talks to [AppController.lanUrl] (never the cloud) with the existing pairing token.
extension AppControllerWaiter on AppController {
  /// The waiter's name sent with every order (set once in settings).
  String get waiterName => _prefs?.getString(_kWaiterName) ?? '';

  Future<void> setWaiterName(String name) async {
    final v = name.trim();
    if (v.isEmpty) {
      await _prefs?.remove(_kWaiterName);
    } else {
      await _prefs?.setString(_kWaiterName, v);
    }
    notifyListeners();
  }

  /// Client for the kassa's Wi-Fi server, or null when the phone has no kassa address (cloud-only
  /// pairing). Credentials go only to a host the user confirmed, like every other call.
  WaiterApi? waiterApi() {
    final url = lanUrl.trim();
    if (url.isEmpty) return null;
    final trusted = _isTrustedUrl(url);
    return WaiterApi(
      baseUrl: url,
      client: _httpClient,
      deviceId: deviceId,
      token: trusted ? syncToken : '',
      licenseToken: trusted ? licenseToken : '',
      appVersion: AppController.appVersion,
    );
  }

  /// A waiter state for the "Ofitsiant" tab (the caller owns and disposes it).
  WaiterController createWaiterController() => WaiterController(
    api: waiterApi,
    waiterName: () => waiterName,
    shopTag: () => currentShopId,
  );
}
