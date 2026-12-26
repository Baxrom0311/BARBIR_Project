// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

/// auth operations of [AppController] (moved out of app_controller.dart, no behaviour change).
extension AppControllerAuth on AppController {
  /// Real phone + password login against the account server. Returns the result; the caller then activates
  /// the chosen shop with [activateShopFromLogin] (same guarded path as the QR pairing).
  Future<LoginResult> loginWithPassword({
    required String phone,
    required String password,
    String baseUrl = kDefaultLoginBaseUrl,
  }) async {
    final cleanPhone = formatUzPhone(phone);
    if (!isValidUzPhone(cleanPhone)) {
      return const LoginResult.fail(
        LoginFailure.invalidCredentials,
        "O'zbekiston telefon raqamini to'liq kiriting: +998 90 123 45 67",
      );
    }
    if (password.isEmpty) {
      return const LoginResult.fail(
        LoginFailure.invalidCredentials,
        'Parolni kiriting',
      );
    }
    final name = await ensureDeviceName();
    final res = await loginWithPhonePassword(
      client: _httpClient,
      baseUrl: baseUrl,
      phone: cleanPhone.replaceAll(' ', ''),
      password: password,
      deviceId: deviceId,
      deviceName: name,
      kind: kDeviceKind,
    );
    if (res.ok) {
      ownerPhone = cleanPhone;
      await _prefs?.setString(_kOwnerPhone, ownerPhone);
      // No name is asked at login: the phone identifies the author until the user sets a name in Settings.
      if (auditorName == "Do'kon egasi") {
        auditorName = cleanPhone;
        await _prefs?.setString(_kAuditorName, auditorName);
      }
      notifyListeners();
    }
    return res;
  }

  /// Activates a shop returned by login through [activateShopViaQr] -> [applyPairingCode], so the
  /// confirm_required / queue_decision / token guards apply exactly as for a scanned QR.
  Future<HealthInfo> activateShopFromLogin(
    LoginShop shop, {
    bool confirmed = false,
    bool discardQueued = false,
  }) => activateShopViaQr(
    shop.pairingUri,
    confirmed: confirmed,
    discardQueued: discardQueued,
  );

  Future<HealthInfo> activateShopViaQr(
    String rawQr, {
    bool confirmed = false,
    bool discardQueued = false,
  }) async {
    final parsed = parsePairingCode(rawQr);
    if (parsed == null) {
      return const HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'invalid_qr',
        uptimeSec: 0,
        error:
            "Noto'g'ri QR-kod. Kompyuterdagi Bari Biz! QR-kodini skanerlang.",
      );
    }
    final health = await applyPairingCode(
      rawQr,
      confirmed: confirmed,
      discardQueued: discardQueued,
    );
    if (health.dbStatus == 'confirm_required' ||
        health.dbStatus == 'queue_decision') {
      return health; // nothing was applied: do not activate the shop
    }
    shopActivated = true;
    loginNotice = null;
    await _prefs?.setBool(_kShopActivated, true);
    notifyListeners();
    return health;
  }

  Future<void> saveSecurityPin(String pin) async {
    final clean = pin.replaceAll(RegExp(r'[^0-9]'), '');
    if (clean.length != 4) return;
    omborPin = clean;
    pinConfigured = true;
    isAuthenticated = true;
    await _secretWrite(_kOmborPin, omborPin);
    await _prefs?.setBool(_kPinConfigured, true);
    notifyListeners();
  }

  /// Seconds left of the brute-force lockout (0 when not locked).
  int get pinLockRemainingSeconds {
    final until = _pinLockedUntil;
    if (until == null) return 0;
    final left = until.difference(DateTime.now()).inSeconds;
    return left > 0 ? left + 1 : 0;
  }

  bool unlockWithPin(String pin) {
    if (pinLockRemainingSeconds > 0) return false;
    final entered = pin.trim();
    // An unset PIN never matches; compare without early exit.
    var diff = entered.length ^ omborPin.length;
    final n = entered.length > omborPin.length
        ? entered.length
        : omborPin.length;
    for (var i = 0; i < n; i++) {
      final a = i < entered.length ? entered.codeUnitAt(i) : 0;
      final b = i < omborPin.length ? omborPin.codeUnitAt(i) : 0;
      diff |= a ^ b;
    }
    if (omborPin.isNotEmpty && diff == 0) {
      _pinFailures = 0;
      _pinRounds = 0;
      _pinLockedUntil = null;
      _persistPinState();
      isAuthenticated = true;
      notifyListeners();
      unawaited(syncAll(silent: true));
      return true;
    }
    _pinFailures++;
    if (_pinFailures >= 5) {
      _pinFailures = 0;
      // Every further round of 5 wrong tries locks for longer (30 s, 2 min, 10 min, 30 min).
      final wait = pinLockDuration(_pinRounds);
      _pinRounds++;
      _pinLockedUntil = DateTime.now().add(wait);
      lastError =
          "Juda ko'p noto'g'ri urinish! ${wait.inSeconds >= 120 ? '${wait.inMinutes} daqiqa' : '${wait.inSeconds} soniya'}dan keyin qayta urining.";
      _persistPinState();
      notifyListeners();
      return false;
    }
    // The counter survives killing the app, so a restart is not a free set of new tries.
    _persistPinState();
    return false;
  }

  /// Stores the brute-force counters (fire and forget: the PIN pad must stay synchronous).
  void _persistPinState() {
    final p = _prefs;
    if (p == null) return;
    unawaited(p.setInt(_kPinFailures, _pinFailures));
    unawaited(p.setInt(_kPinRounds, _pinRounds));
    final until = _pinLockedUntil;
    if (until == null) {
      unawaited(p.remove(_kPinLockedUntil));
    } else {
      unawaited(p.setInt(_kPinLockedUntil, until.millisecondsSinceEpoch));
    }
  }

  void lockApp() {
    isAuthenticated = false;
    // Close every open screen so the PIN screen is not hidden under one.
    appNavigatorKey.currentState?.popUntil((route) => route.isFirst);
    notifyListeners();
  }

  Future<void> switchAccountToLogin() async {
    shopActivated = false;
    pinConfigured = false;
    isAuthenticated = false;
    appNavigatorKey.currentState?.popUntil((route) => route.isFirst);
    await _prefs?.setBool(_kShopActivated, false);
    await _prefs?.setBool(_kPinConfigured, false);
    notifyListeners();
  }
}
