// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

/// What scanning a pairing QR would change (shown to the user BEFORE anything is applied).
class PairingPlan {
  const PairingPlan({
    required this.config,
    required this.host,
    required this.hostChanges,
    required this.shopChanges,
    required this.untrustedHost,
    required this.newToken,
    required this.queued,
    this.queueForOtherShop = false,
    this.otherShop = false,
  });

  final PairingConfig config;

  /// Host shown to the user (cloud host, or the LAN address for a LAN-only QR).
  final String host;

  /// The QR points to another cloud or LAN host than the current one.
  final bool hostChanges;

  /// The token changes (or is dropped): this is another shop / another login.
  final bool shopChanges;
  final bool untrustedHost;
  final String newToken;

  /// Events waiting in the outbox right now.
  final int queued;

  /// The queue is tagged with another real shop id than the shop this code is for (e.g. the owner logged
  /// out of shop A and now logs in to shop B).
  final bool queueForOtherShop;

  /// The code is for a different shop than the one the phone holds data of.
  final bool otherShop;

  bool get needsConfirmation => hostChanges || shopChanges || untrustedHost;

  /// Queued events belong to the old shop and must not be sent to the new one.
  bool get needsQueueDecision =>
      (shopChanges && queued > 0) || (queueForOtherShop && queued > 0);
}

/// sync operations of [AppController] (moved out of app_controller.dart, no behaviour change).
extension AppControllerSync on AppController {
  /// Picks the endpoint for this cycle: LAN when it answers within the short timeout, else the cloud.
  Future<({SyncRoute route, HealthInfo health})> _resolveRoute({
    bool silent = false,
  }) async {
    HealthInfo? lanHealth;
    // Silent (timer) cycles leave a route alone while its token is known to be refused.
    final lanOk = lanUrl.isNotEmpty && !(silent && needsRepairLan);
    final cloudOk = cloudUrl.isNotEmpty && !(silent && needsRepairCloud);
    if (lanOk) {
      lanHealth = await _apiFor(
        lanUrl,
      ).checkHealth(timeout: const Duration(milliseconds: 1500));
    }
    final route = chooseRoute(
      lanUrl: lanOk ? lanUrl : '',
      cloudUrl: cloudOk ? cloudUrl : '',
      lanReachable: lanHealth?.ok == true,
    );
    switch (route) {
      case SyncRoute.lan:
        return (route: route, health: lanHealth!);
      case SyncRoute.cloud:
        final h = await _apiFor(
          cloudUrl,
        ).checkHealth(timeout: const Duration(seconds: 5));
        return (route: h.ok ? route : SyncRoute.none, health: h);
      case SyncRoute.none:
        return (
          route: route,
          health:
              lanHealth ??
              const HealthInfo(
                ok: false,
                storage: '-',
                dbStatus: 'offline',
                uptimeSec: 0,
                error: 'Server manzili kiritilmagan',
              ),
        );
    }
  }

  String get _routeUrl => activeRoute == SyncRoute.lan ? lanUrl : cloudUrl;

  Future<HealthInfo> testConnection() async {
    final r = await _resolveRoute();
    final health = r.health;
    isOnline = health.ok;
    activeRoute = health.ok ? r.route : SyncRoute.none;
    if (health.ok) {
      connectedServerVersion = health.serverVersion;
      if (health.storeName != null && health.storeName!.isNotEmpty) {
        storeName = health.storeName!;
        await _prefs?.setString(_kStoreName, storeName);
      }
    }
    lastError = health.ok ? null : health.error;
    notifyListeners();
    return health;
  }

  /// Describes what the QR would change; null when the code is invalid.
  PairingPlan? planPairing(String raw) {
    final cfg = parsePairingCode(raw);
    if (cfg == null) return null;
    final cfgIsLan = isLanUrl(cfg.serverUrl);
    final cloudChanges =
        !cfgIsLan && AppController._hostOf(cfg.serverUrl) != AppController._hostOf(cloudUrl);
    final lanTarget = cfgIsLan ? cfg.serverUrl : cfg.lanUrl;
    final lanChanges =
        lanTarget != null &&
        AppController._hostOf(lanTarget) != AppController._hostOf(lanUrl);
    // A new cloud host never inherits the old token: it would be sent to a stranger.
    final newToken = cfg.syncToken ?? (cloudChanges ? '' : syncToken);
    // The same shop logging in again (new session token, same server shop id) is not a shop change.
    final cfgShop = (cfg.shopId ?? '').trim();
    final sameShop = cfgShop.isNotEmpty && cfgShop == shopId;
    final shopChanges =
        syncToken.isNotEmpty && newToken != syncToken && !sameShop;
    final queueForOtherShop =
        outbox.isNotEmpty &&
        cfgShop.isNotEmpty &&
        queueBelongsToOtherShop(outboxShopId, '$kRealShopPrefix$cfgShop');
    final otherShop =
        shopChanges ||
        queueForOtherShop ||
        (cfgShop.isNotEmpty && shopId.isNotEmpty && cfgShop != shopId);
    final untrusted =
        (!cfgIsLan && !_isTrustedUrl(cfg.serverUrl)) ||
        (lanTarget != null && !_isTrustedUrl(lanTarget));
    return PairingPlan(
      config: cfg,
      host: AppController._hostOf(cfg.serverUrl),
      hostChanges: cloudChanges || lanChanges,
      shopChanges: shopChanges,
      untrustedHost: untrusted,
      newToken: newToken,
      queued: outbox.length,
      queueForOtherShop: queueForOtherShop,
      otherShop: otherShop,
    );
  }

  /// Applies a scanned pairing QR. Switching host or shop needs [confirmed] (the UI asks the user and shows
  /// the host). When the shop changes and events are queued, [discardQueued] must be true: the old shop's
  /// events are dropped instead of being sent to the new shop.
  Future<HealthInfo> applyPairingCode(
    String raw, {
    bool confirmed = false,
    bool discardQueued = false,
  }) async {
    final plan = planPairing(raw);
    if (plan == null) {
      return const HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'invalid_qr',
        uptimeSec: 0,
        error: "Noto'g'ri QR-kod. Kompyuterdagi Bari Biz! QR-kodini skanerlang.",
      );
    }
    final config = plan.config;
    if (!confirmed && plan.needsConfirmation) {
      return HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'confirm_required',
        uptimeSec: 0,
        error:
            "${plan.host} manziliga ulanishni tasdiqlang — ma'lumotlaringiz shu serverga yuboriladi",
        pendingHost: plan.host,
      );
    }
    if (plan.needsQueueDecision) {
      if (!discardQueued) {
        return HealthInfo(
          ok: false,
          storage: '-',
          dbStatus: 'queue_decision',
          uptimeSec: 0,
          error:
              "Navbatda ${plan.queued} ta yuborilmagan amal bor. Ular eski do'konniki — yangi do'konga yuborilmaydi. Avval o'chirishni tasdiqlang.",
          pendingHost: plan.host,
        );
      }
      outbox = [];
      await _persistOutbox();
      await _clearEpochArchive();
    }
    if (plan.otherShop) {
      // Cached catalog (with cost prices), history, count draft, rejected-event notes and the cafe
      // feature profile belong to the old shop.
      await _wipeShopData();
    }

    await updateSettings(
      newServerUrl: config.serverUrl,
      newSyncToken: plan.newToken,
      newAuditorName: auditorName,
      newStoreName: config.storeName,
      // A cloud pairing replaces the old LAN address (it may belong to another shop).
      newLanUrl: isLanUrl(config.serverUrl) ? config.lanUrl : (config.lanUrl ?? ''),
      newShopId: config.shopId,
    );

    final health = await testConnection();
    if (health.ok) {
      await syncAll();
      if (needsRepair) return _repairNeeded();
    }
    return health;
  }

  HealthInfo _repairNeeded() => HealthInfo(
    ok: false,
    storage: '-',
    dbStatus: 'unauthorized',
    uptimeSec: 0,
    error: failureMessage(SyncFailureKind.reauth),
  );

  Future<HealthInfo> autoDiscoverLocalPos({
    bool activateShop = false,
    bool confirmed = false,
  }) async {
    final found = await discoverLocalPos(
      timeout: const Duration(milliseconds: 2000),
    );
    if (found == null) {
      const err = HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'not_found',
        uptimeSec: 0,
        error:
            "Wi-Fi tarmog'ida ochiq Bari Biz! POS topilmadi. Kompyuterda POS ochiq va telefon bitta Wi-Fi'da ekanini tekshiring.",
      );
      lastError = err.error;
      notifyListeners();
      return err;
    }

    // SECURITY: the POS never broadcasts its token. Without a token (never paired by QR) the phone
    // cannot authenticate, so we stop here and ask for the pairing QR instead of connecting blindly.
    if (syncToken.trim().isEmpty) {
      const err = HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'token_required',
        uptimeSec: 0,
        error:
            "POS topildi, lekin ulanish uchun kompyuterdagi QR-kodni skanerlash kerak (xavfsizlik uchun token Wi-Fi orqali yuborilmaydi).",
      );
      lastError = err.error;
      notifyListeners();
      return err;
    }
    // SECURITY: any device can answer the broadcast; the token goes only to a host the user confirmed.
    if (!confirmed && !_isTrustedUrl(found.serverUrl)) {
      final err = HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'confirm_required',
        uptimeSec: 0,
        error: "Topilgan POS (${found.ip}) ni tasdiqlang",
        pendingHost: found.ip,
      );
      lastError = err.error;
      notifyListeners();
      return err;
    }
    await updateSettings(
      newServerUrl: found.serverUrl,
      newSyncToken: syncToken,
      newAuditorName: auditorName,
      newStoreName: found.storeName,
    );
    if (activateShop) {
      shopActivated = true;
      await _prefs?.setBool(_kShopActivated, true);
    }

    final health = await testConnection();
    if (health.ok) {
      await syncAll();
      if (needsRepair) return _repairNeeded();
    }
    return health;
  }

  /// Two-way Ombor synchronization, server first:
  /// 1. Picks ONE endpoint for the whole cycle (LAN if it answers fast, else the cloud), so an event is never
  ///    sent to both. The event id is the idempotency key either way.
  /// 2. Pushes the persistent outbox in 50-event batches; only ids in `accepted_ids` leave the queue.
  /// 3. Pulls the catalog ONLY once the outbox is empty (zero overwrites), then movement history.
  /// Failures: 401 stops automatic sync (re-pair), 402/409 are shown, everything else backs off exponentially.
  /// Silent (timer) calls respect the backoff; user-initiated calls always try.
  Future<bool> syncAll({bool silent = false}) async {
    if (silent) {
      // Automatic sync runs only while the app is on screen.
      if (!_foreground) return false;
      // Stop only when every configured route needs re-pairing (a cloud 401 must not block the LAN, and v.v.).
      final cloudBlocked = cloudUrl.isEmpty || needsRepairCloud;
      final lanBlocked = lanUrl.isEmpty || needsRepairLan;
      if (needsRepair && cloudBlocked && lanBlocked) return false;
      final next = _nextAttemptAt;
      if (next != null && DateTime.now().isBefore(next)) return false;
    }
    if (isSyncing) {
      _pendingResync = true;
      return false;
    }
    isSyncing = true;
    _pendingResync = false;
    // A silent (timer) cycle only tells the UI when something visible changed: no rebuild per tick.
    final startSig = _uiSignature();
    var dataChanged = false;
    if (!silent) {
      lastError = null;
      notifyListeners();
    }

    var attempted = SyncRoute.none;
    try {
      final resolved = await _resolveRoute(silent: silent);
      String? lanHint;
      if (lanUrl.isNotEmpty &&
          resolved.route != SyncRoute.lan &&
          _enableLanDiscovery) {
        final discovered = await discoverLocalPos(
          timeout: const Duration(milliseconds: 1400),
        );
        if (discovered != null && discovered.serverUrl != lanUrl) {
          // SECURITY: any device on the Wi-Fi can answer a UDP broadcast, so the app must NOT silently
          // repoint itself (and send its token/sales) to whoever answers first. Offer it to the user instead.
          lanHint =
              "Yangi POS topildi (${discovered.ip}). Ulash uchun Sozlamalar → Wi-Fi'dan topish tugmasini bosing.";
        }
      }

      if (resolved.route == SyncRoute.none) {
        throw SyncException(
          SyncFailureKind.transient,
          resolved.health.error ?? failureMessage(SyncFailureKind.transient),
        );
      }
      activeRoute = resolved.route;
      attempted = resolved.route;
      final api = _apiFor(_routeUrl);
      final health = resolved.health;
      connectedServerVersion = health.serverVersion;
      if (health.storeName != null &&
          health.storeName!.isNotEmpty &&
          health.storeName != storeName) {
        storeName = health.storeName!;
        await _prefs?.setString(_kStoreName, storeName);
      }

      if (outboxIsForeign) {
        throw const SyncException(
          SyncFailureKind.conflict,
          "Navbatdagi amallar boshqa do'konga tegishli — o'sha do'konga telefon va parol bilan kiring yoki Sozlamalarda navbatni tozalang",
        );
      }

      // Server restore: only the cloud's data epoch counts (the LAN route is a desktop kassa).
      final isCloud = attempted == SyncRoute.cloud;
      var repushedNow = isCloud
          ? await _noteServerEpoch(health.dataEpoch)
          : 0;
      var rejectedNow = 0;
      var pushedAny = false;
      while (outbox.isNotEmpty) {
        final batch = outbox.take(50).toList();
        final res = await api.pushSyncResult(batch);
        if (res.handledNothing) {
          // Empty / non-JSON 200 or nothing acknowledged: keep everything queued and retry with backoff.
          throw SyncException(
            SyncFailureKind.transient,
            failureMessage(SyncFailureKind.transient),
          );
        }
        final acceptedSet = res.accepted.toSet();
        if (isCloud && acceptedSet.isNotEmpty) {
          await _archiveAccepted(
            batch.where((e) => acceptedSet.contains(e.id)),
          );
        }
        if (res.rejected.isNotEmpty) {
          // Rejected for good: remember them (bounded) and let the queue move on.
          final rej = res.rejected.toSet();
          final nowIso = DateTime.now().toUtc().toIso8601String();
          failedEvents = [
            ...failedEvents,
            for (final e in batch.where((e) => rej.contains(e.id)))
              FailedSyncEvent(
                id: e.id,
                eventType: e.eventType,
                entityId: e.entityId,
                failedAt: nowIso,
              ),
          ];
          if (failedEvents.length > _maxFailedEvents) {
            failedEvents = failedEvents.sublist(
              failedEvents.length - _maxFailedEvents,
            );
          }
          rejectedNow += rej.length;
          await _persistFailedEvents();
        }
        pushedAny = true;
        outbox = removeAcknowledged(outbox, [
          ...res.accepted,
          ...res.rejected,
        ]);
        movements = movements
            .map(
              (m) => (acceptedSet.contains(m.id) ||
                      acceptedSet.contains('ev-${m.id}') ||
                      (m.id.length > 3 &&
                          acceptedSet.contains('ev-${m.id.substring(3)}')))
                  ? m.copyWith(synced: true)
                  : m,
            )
            .toList();
        await _persistOutbox();
        await _persistMovements();
        if (isCloud) repushedNow += await _noteServerEpoch(res.dataEpoch);
      }

      var catalogChanged = false;
      if (outbox.isEmpty) {
        final pull = await api.fetchCatalog();
        if (outbox.isEmpty) {
          catalogChanged = await _applyCatalogPull(pull);
          lastCatalogPullAt = DateTime.now();
        }
      }

      // Movements only when something moved (or now and then as a safety net).
      var movementsChanged = false;
      if (pushedAny || catalogChanged || _unchangedPolls % 4 == 0) {
        movementsChanged = await _pullMovementsSafe(api);
      }
      if (pushedAny || catalogChanged || movementsChanged) {
        _unchangedPolls = 0;
        dataChanged = true;
      } else {
        _unchangedPolls++;
      }
      // Cafe profile: throttled to once a minute on timer cycles, forced on a manual sync.
      if (await _pullFeaturesSafe(api, force: !silent)) dataChanged = true;

      _syncFailures = 0;
      _nextAttemptAt = null;
      if (attempted == SyncRoute.lan) {
        needsRepairLan = false;
      } else {
        needsRepairCloud = false;
      }
      lastFailure = null;
      isOnline = true;
      lastSyncInfo = formatTashkentDateTime(
        DateTime.now().toUtc().toIso8601String(),
      );
      lastError =
          lanHint ??
          (rejectedNow > 0
              ? "$rejectedNow ta amal server tomonidan rad etildi"
              : (repushedNow > 0 ? epochRepushMessage(repushedNow) : null));
      return true;
    } on SyncException catch (e) {
      if (e.sessionRevoked) {
        await handleSessionRevoked();
        return false;
      }
      _recordFailure(e.kind, e.message, silent: silent, route: attempted);
      return false;
    } catch (e) {
      _recordFailure(
        SyncFailureKind.transient,
        e.toString().replaceFirst('Exception: ', ''),
        silent: silent,
        route: attempted,
      );
      return false;
    } finally {
      isSyncing = false;
      if (!silent || dataChanged || _uiSignature() != startSig) {
        notifyListeners();
      }
      if (_pendingResync) {
        _pendingResync = false;
        unawaited(syncAll(silent: true));
      }
    }
  }

  /// Applies a data epoch the cloud reported (see [applyEpoch]). Returns how many archived events went
  /// back into the outbox (0 unless the server was restored).
  Future<int> _noteServerEpoch(String seen) async {
    if (seen.trim().isEmpty) return 0;
    final host = AppController._hostOf(cloudUrl);
    final stored = storedEpochFor(_prefs?.getString(_kDataEpoch), host);
    // An archive of another shop is never sent here.
    final archive = queueBelongsToOtherShop(eventArchiveShop, currentShopId)
        ? const <ArchivedEvent>[]
        : pruneArchive(eventArchive, DateTime.now());
    final d = applyEpoch(
      storedEpoch: stored,
      newEpoch: seen,
      outbox: outbox,
      archive: archive,
    );
    if (d.epochToStore != stored) {
      await _prefs?.setString(
        _kDataEpoch,
        encodeStoredEpoch(host, d.epochToStore),
      );
    }
    if (d.repushed > 0) {
      outbox = d.outbox;
      await _persistOutbox();
    }
    return d.repushed;
  }

  /// Keeps the events the cloud just accepted (bounded, see [archiveAccepted]) for a re-push after a restore.
  Future<void> _archiveAccepted(Iterable<PendingOutboxEvent> accepted) async {
    final tag = currentShopId;
    if (eventArchiveShop != tag) {
      if (queueBelongsToOtherShop(eventArchiveShop, tag)) eventArchive = [];
      eventArchiveShop = tag;
    }
    eventArchive = archiveAccepted(eventArchive, accepted, DateTime.now());
    await _persistEventArchive();
  }

  void _recordFailure(
    SyncFailureKind kind,
    String message, {
    required bool silent,
    SyncRoute route = SyncRoute.none,
  }) {
    isOnline = false;
    activeRoute = SyncRoute.none;
    lastFailure = kind;
    if (kind == SyncFailureKind.reauth) {
      // Only the route that answered 401/403 needs re-pairing.
      if (route == SyncRoute.lan) {
        needsRepairLan = true;
      } else {
        needsRepairCloud = true;
      }
    } else {
      _syncFailures++;
      _nextAttemptAt = DateTime.now().add(backoffDelay(_syncFailures));
    }
    // Problems the user must act on are always shown; plain network trouble only for manual syncs.
    if (kind != SyncFailureKind.transient || !silent) lastError = message;
  }

  /// Refreshes the cafe feature profile (at most once a minute from timer cycles). A server without the
  /// endpoint (old cloud, the kassa's Wi-Fi server) answers null and the cached profile stays.
  /// Returns true when the cached profile changed.
  Future<bool> _pullFeaturesSafe(BariBizApiClient api, {bool force = false}) async {
    final last = _featuresCheckedAt;
    final now = DateTime.now();
    if (!force && last != null && now.difference(last) < const Duration(minutes: 1)) {
      return false;
    }
    _featuresCheckedAt = now;
    final modulesChanged = await _pullModulesSafe(api);
    final f = await api.fetchShopFeatures();
    if (f == null) return modulesChanged;
    if (f.businessType == shopFeatures.businessType &&
        jsonEncode(f.toJson()) == jsonEncode(shopFeatures.toJson())) {
      return modulesChanged;
    }
    await _setShopFeatures(f);
    return true;
  }

  /// Refreshes the business type + modules (same throttle as the cafe profile). A server without the endpoint
  /// answers null and the cached value stays. Returns true when it changed.
  Future<bool> _pullModulesSafe(BariBizApiClient api) async {
    final m = await api.fetchShopModules();
    if (m == null) return false;
    if (jsonEncode(m.toJson()) == jsonEncode(businessModules.toJson())) {
      return false;
    }
    await _setShopModules(m);
    return true;
  }

  /// What the UI shows of a sync cycle; a silent cycle notifies listeners only when this changed.
  String _uiSignature() => [
    isOnline,
    activeRoute.index,
    lastFailure?.index,
    lastError,
    outbox.length,
    failedEvents.length,
    needsRepairCloud,
    needsRepairLan,
    connectedServerVersion,
    storeName,
    lastSyncInfo,
  ].join('|');

  /// Applies a catalog answer. A complete answer replaces the cache; a possibly cut-short one only
  /// updates/adds, so no product disappears. Nothing is written or rebuilt when nothing changed.
  /// Returns true when the catalog changed.
  Future<bool> _applyCatalogPull(CatalogPull pull) async {
    final remote = pull.products.where((p) => p.isActive).toList();
    final List<Product> next;
    if (pull.complete) {
      next = remote;
    } else {
      final seen = {for (final p in remote) p.id};
      next = [...remote, ...products.where((p) => !seen.contains(p.id))]
        ..sort((a, b) => a.name.compareTo(b.name));
    }
    String sig(List<Product> l) => jsonEncode(l.map((p) => p.toJson()).toList());
    if (sig(next) == sig(products)) return false;
    products = next;
    await _persistCatalog();
    return true;
  }

  /// Wipes everything cached about the current shop (catalog with cost prices, history, count draft,
  /// rejected-event notes, the accepted-events archive and the last server epoch). The unsent outbox is NOT
  /// touched: it is tied to its shop id.
  Future<void> _wipeShopData() async {
    products = [];
    movements = [];
    failedEvents = [];
    stocktake = null;
    lastCatalogPullAt = null;
    _unchangedPolls = 0;
    _featuresCheckedAt = null;
    await _setShopFeatures(ShopFeatures.shop);
    await _setShopModules(BusinessModules.unknown);
    await _persistCatalog();
    await _persistMovements();
    await _persistFailedEvents();
    await _persistStocktake();
    await _clearEpochArchive();
  }

  /// (Re)arms the next automatic poll. Only while the app is in the foreground; the interval stretches
  /// while nothing changes.
  void _scheduleAutoSync() {
    _autoSyncTimer?.cancel();
    _autoSyncTimer = null;
    if (_disposed || !_enableLanDiscovery || !_foreground) return;
    _autoSyncTimer = Timer(pollInterval(_unchangedPolls), () async {
      await syncAll(silent: true);
      _scheduleAutoSync();
    });
  }

  /// App lifecycle: polling stops in the background and restarts on return; a long absence locks the app.
  void handleLifecycle(AppLifecycleState state, {DateTime? now}) {
    final t = now ?? DateTime.now();
    if (state == AppLifecycleState.resumed) {
      final away = _backgroundedAt;
      _backgroundedAt = null;
      _foreground = true;
      if (away != null &&
          isAuthenticated &&
          shouldLockAfterBackground(t.difference(away))) {
        lockApp();
      }
      _unchangedPolls = 0;
      if (_enableLanDiscovery) {
        unawaited(syncAll(silent: true));
        _scheduleAutoSync();
      }
    } else if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.hidden) {
      _backgroundedAt ??= t;
      _foreground = false;
      _autoSyncTimer?.cancel();
      _autoSyncTimer = null;
    }
  }

  /// Merges the latest server movements into the local list. True when the stored list changed.
  Future<bool> _pullMovementsSafe(BariBizApiClient api) async {
    try {
      final remoteMovs = await api.fetchMovements(limit: 80);
      if (remoteMovs.isEmpty) return false;
      final weighedIds = {
        for (final p in products)
          if (p.isWeighed) p.id,
      };
      final unitById = {
        for (final p in products)
          if (p.isWeighed) p.id: p.unit,
      };
      final merged = <String, WarehouseMovement>{};
      for (final m in movements) {
        merged[m.id] = m;
      }
      for (final rm in remoteMovs) {
        // Grams must never be shown as dona: keep what we already knew about the product.
        final weighed =
            rm.isWeighed ||
            merged[rm.id]?.isWeighed == true ||
            weighedIds.contains(rm.productId);
        merged[rm.id] = weighed && !rm.isWeighed
            ? rm.copyWith(isWeighed: true, unit: unitById[rm.productId])
            : rm;
      }
      for (final e in merged.entries.toList()) {
        // The server copy carries no unit: take it from the product (litr/metr, not always kg).
        if (weighedIds.contains(e.value.productId)) {
          merged[e.key] = e.value.copyWith(
            isWeighed: true,
            unit: unitById[e.value.productId],
          );
        }
      }
      var next = merged.values.toList()
        ..sort((a, b) => b.createdAt.compareTo(a.createdAt));
      if (next.length > 150) {
        next = next.take(150).toList();
      }
      String sig(List<WarehouseMovement> l) =>
          jsonEncode(l.take(150).map((e) => e.toJson()).toList());
      if (sig(next) == sig(movements)) return false;
      movements = next;
      await _persistMovements();
      return true;
    } catch (_) {
      return false;
    }
  }
}
