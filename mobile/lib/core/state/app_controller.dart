import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart'
    show AppLifecycleState, WidgetsBinding, WidgetsBindingObserver;
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:http/http.dart' as http;
import 'package:shared_preferences/shared_preferences.dart';

import '../../models/business_modules.dart';
import '../../models/price_lists.dart';
import '../../models/product.dart';
import '../../models/shop_features.dart';
import '../../models/stocktake.dart';
import '../../models/sync_event.dart';
import '../../models/warehouse_movement.dart';
import '../services/ai_api.dart';
import '../services/analytics_api.dart';
import '../services/api_client.dart';
import '../services/cafe_stats_api.dart';
import '../services/price_lists_api.dart';
import '../services/device_api.dart';
import '../services/device_identity.dart';
import '../services/epoch_logic.dart';
import '../app_navigator.dart';
import '../services/lan_discovery.dart';
import '../services/login_api.dart';
import '../services/outbox_store.dart';
import '../services/shifts_api.dart';
import '../services/sync_logic.dart';
import '../services/waiter_api.dart';
import 'waiter_controller.dart';
import '../utils/formatters.dart';
import '../utils/intake_math.dart';
import '../../models/receipt_draft.dart';
import '../utils/barcode_gen.dart';
import '../utils/delivery_session.dart';
import '../utils/supplier_memory.dart';
import '../utils/pairing_parser.dart';
import '../utils/pin_lock.dart';
import '../utils/stocktake_code.dart';

part 'app_controller_auth.dart';
part 'app_controller_sync.dart';
part 'app_controller_catalog.dart';
part 'app_controller_stocktake.dart';
part 'app_controller_devices.dart';
part 'app_controller_ai.dart';
part 'app_controller_analytics.dart';
part 'app_controller_shifts.dart';
part 'app_controller_waiter.dart';

// Storage keys / keystore settings (library-private so the part files can use them).
const _kServerUrl = 'baribiz_server_url';
const _kCloudUrl = 'baribiz_cloud_url';
const _kLanUrl = 'baribiz_lan_url';
const _kSyncToken = 'baribiz_sync_token';
const _kDeviceId = 'baribiz_device_id';
const _kStoreName = 'baribiz_store_name';
const _kOwnerPhone = 'baribiz_owner_phone';
const _kOmborPin = 'baribiz_ombor_pin';
const _kAuditorName = 'baribiz_auditor_name';
const _kDarkMode = 'baribiz_dark_mode';
const _kCatalog = 'baribiz_cached_products';
const _kOutbox = 'baribiz_sync_outbox';
const _kMovements = 'baribiz_warehouse_movements';
const _kShopActivated = 'baribiz_shop_activated';
const _kPinConfigured = 'baribiz_pin_configured';
const _kLicenseToken = 'baribiz_license_token';
const _kStocktake = 'baribiz_stocktake_draft';
const _kFailedEvents = 'baribiz_failed_events';
const _kRecentSuppliers = 'baribiz_recent_suppliers';
const _kOutboxShop = 'baribiz_outbox_shop';
const _kEventArchive = 'baribiz_event_archive';
const _kDataEpoch = 'baribiz_data_epoch';
const _kTrustedHosts = 'baribiz_trusted_hosts';
const _kShopFeatures = 'baribiz_shop_features';
const _kShopModules = 'baribiz_shop_modules';
const _kShopId = 'baribiz_shop_id';
const _kPinFailures = 'baribiz_pin_failures';
const _kPinRounds = 'baribiz_pin_rounds';
const _kPinLockedUntil = 'baribiz_pin_locked_until';
const int _maxFailedEvents = 50;
const FlutterSecureStorage _secure = FlutterSecureStorage();
const Duration _secureTimeout = Duration(seconds: 3);

class BarcodeLookupResult {
  const BarcodeLookupResult({
    required this.product,
    required this.matchedPackBarcode,
    this.markingCode,
  });

  final Product product;
  final bool matchedPackBarcode;
  final String? markingCode;
}

/// Focused, Offline-First Android Warehouse & Intake Companion Controller.
/// Dedicated exclusively to fast Product Add/Edit, Kirim (Prihod), Spisaniye,
/// Delete, Camera Barcode Scanning, and real-time two-way sync with Desktop POS Ombor.
class AppController extends ChangeNotifier with WidgetsBindingObserver {
  static const defaultServerUrl = 'https://pos.baribiz.uz';
  static const appVersion = '1.1.1';

  AppController({http.Client? httpClient})
    : _httpClient = httpClient ?? http.Client();

  final http.Client _httpClient;
  SharedPreferences? _prefs;

  // Secrets (sync token, PIN, activation password) live in the platform keystore, not in plain
  // SharedPreferences. If the keystore is unavailable (e.g. unit tests) we fall back to prefs.
  // A hung keystore must never freeze startup: after this we fall back to SharedPreferences.

  Future<String?> _secretRead(String key) async {
    try {
      final v = await _secure.read(key: key).timeout(_secureTimeout);
      if (v != null && v.isNotEmpty) return v;
      // One-time migration of values written by older versions into the keystore
      final legacy = _prefs?.getString(key);
      if (legacy != null && legacy.isNotEmpty) {
        await _secure.write(key: key, value: legacy).timeout(_secureTimeout);
        await _prefs?.remove(key);
        return legacy;
      }
      return null;
    } catch (_) {
      return _prefs?.getString(key);
    }
  }

  Future<void> _secretWrite(String key, String value) async {
    try {
      await _secure.write(key: key, value: value).timeout(_secureTimeout);
      await _prefs?.remove(key);
    } catch (_) {
      // Keystore unavailable: the value still has to be kept. Remembered so it can be shown / logged.
      secretsInPlainPrefs = true;
      debugPrint('BariBiz: keystore write failed, "$key" kept in preferences');
      await _prefs?.setString(key, value);
    }
  }

  /// True once a secret had to be stored in plain preferences because the keystore failed.
  bool secretsInPlainPrefs = false;

  Timer? _autoSyncTimer;
  int _pinFailures = 0;
  int _pinRounds = 0;
  DateTime? _pinLockedUntil;

  /// The app is visible (automatic sync runs only then).
  bool _foreground = true;
  DateTime? _backgroundedAt;
  bool _disposed = false;

  /// Consecutive successful polls that found nothing new (stretches the poll interval).
  int _unchangedPolls = 0;

  /// When the catalog was last confirmed by the server (null = never since start).
  DateTime? lastCatalogPullAt;

  /// Server id of the shop this phone is signed in to ('' = unknown, e.g. paired by an old QR). Kept
  /// after logout so queued events stay tied to their shop.
  String shopId = '';

  /// Cloud server (default path, works from anywhere). Comes from the pairing QR.
  String cloudUrl = defaultServerUrl;

  /// Optional desktop kassa on the local Wi-Fi (fast path, used only while it answers quickly).
  String lanUrl = '';

  /// The address shown/edited in settings: the cloud one, or the LAN one when no cloud is set.
  String get serverUrl => cloudUrl.isNotEmpty ? cloudUrl : lanUrl;
  // No built-in token: it is received only through the pairing QR / manual entry.
  String syncToken = '';
  // Signed shop license token received from the POS during Wi-Fi sync.
  String licenseToken = '';
  String deviceId = 'baribiz-mob-1';

  /// Friendly name sent to the server ("Samsung SM-A155F"), resolved lazily.
  String deviceName = '';

  /// One-shot message for the login screen (e.g. the device was disconnected remotely).
  String? loginNotice;
  String storeName = 'Bari Biz!';
  String ownerPhone = '';
  // No default PIN: the user creates one on first launch (auth stage 1).
  String omborPin = '';
  String auditorName = "Do'kon egasi";
  bool darkMode = false;

  // 3-Stage Mobile Security Auth (mirrors Desktop POS):
  //   stage 0 = First-time activation (QR / Wi-Fi Auto-Find OR Name + Phone + Password)
  //   stage 1 = Create & confirm 4-digit personal PIN
  //   stage 2 = Quick 4-digit PIN unlock
  bool shopActivated = false;
  bool pinConfigured = false;
  bool isAuthenticated = false;

  int get authStage {
    if (!shopActivated) return 0;
    if (!pinConfigured) return 1;
    return 2;
  }

  bool isOnline = false;

  /// Endpoint used by the last successful sync cycle.
  SyncRoute activeRoute = SyncRoute.none;

  /// 401/403 per route: the shop token is not accepted on that route. Automatic sync on THAT route stops until
  /// the phone is paired again, the other route keeps working.
  bool needsRepairCloud = false;
  bool needsRepairLan = false;
  bool get needsRepair => needsRepairCloud || needsRepairLan;

  /// Which route needs re-pairing, for the status line (null when none).
  String? get repairRouteLabel {
    if (needsRepairCloud && needsRepairLan) return 'server va Wi-Fi';
    if (needsRepairCloud) return 'server';
    if (needsRepairLan) return 'Wi-Fi kassa';
    return null;
  }

  /// Events the server rejected for good (bounded), removed from the outbox so they cannot block it.
  List<FailedSyncEvent> failedEvents = [];

  /// Suppliers used on this phone, most recent first (at most [kMaxRecentSuppliers]).
  List<String> recentSuppliers = [];

  /// Shop identity the queued outbox events belong to ('' when the outbox is empty).
  String outboxShopId = '';

  /// Entries skipped as corrupt while loading local data (outbox/catalog/movements).
  int skippedCorruptEntries = 0;

  /// Hosts the user confirmed (pairing dialog, manual entry, or already configured before this version).
  /// The token and licence are never sent anywhere else.
  Set<String> _trustedHosts = {};

  static String _hostOf(String url) =>
      (Uri.tryParse(url.trim())?.host ?? '').toLowerCase();

  bool _isTrustedUrl(String url) {
    final h = _hostOf(url);
    return h.isNotEmpty && _trustedHosts.contains(h);
  }

  /// True when [url]'s host was confirmed by the user (or is the built-in cloud host).
  bool isHostTrusted(String url) => _isTrustedUrl(url);

  Future<void> _trustUrl(String url) async {
    final h = _hostOf(url);
    if (h.isEmpty || _trustedHosts.contains(h)) return;
    _trustedHosts = {..._trustedHosts, h};
    await _prefs?.setString(_kTrustedHosts, jsonEncode(_trustedHosts.toList()));
  }

  /// Identity of the shop the phone is currently paired with.
  String get currentShopId =>
      shopTag(shopId: shopId, token: syncToken, host: _hostOf(cloudUrl));

  /// Queued events belong to another shop than the one the phone is paired with now.
  bool get outboxIsForeign =>
      outbox.isNotEmpty && queueBelongsToOtherShop(outboxShopId, currentShopId);
  SyncFailureKind? lastFailure;
  int _syncFailures = 0;
  DateTime? _nextAttemptAt;
  bool isSyncing = false;
  bool _pendingResync = false;
  bool _enableLanDiscovery = false;
  String? lastError;
  String? lastSyncInfo;
  String? connectedServerVersion;

  List<Product> products = [];

  /// Cafe / fast-food profile of the paired shop (cached; a plain shop until the server says otherwise).
  ShopFeatures shopFeatures = ShopFeatures.shop;

  /// Fast-food or cafe: the "Qoldiqsiz (taom)" switch and the dish badges are shown.
  bool get isCafeMode => shopFeatures.isCafe;

  /// Business type and modules of the paired shop (cached; unknown = nothing hidden).
  BusinessModules businessModules = BusinessModules.unknown;

  /// Whether the screens / buttons of module [code] (`nasiya`, `reorder` ...) are shown.
  bool hasModule(String code) => businessModules.has(code);

  /// Last time the feature profile was asked from the server (throttles the 4 s timer cycles).
  DateTime? _featuresCheckedAt;
  List<WarehouseMovement> movements = [];
  List<PendingOutboxEvent> outbox = [];

  /// Events the cloud accepted (bounded, oldest first), pushed again when the server was restored
  /// (data epoch changed). Tagged with [eventArchiveShop] like the outbox.
  List<ArchivedEvent> eventArchive = [];
  String eventArchiveShop = '';
  StocktakeDraft? stocktake;

  BariBizApiClient _apiFor(String url) {
    // SECURITY: credentials go only to hosts the user confirmed.
    final trusted = _isTrustedUrl(url);
    return BariBizApiClient(
      baseUrl: url,
      syncToken: trusted ? syncToken : '',
      deviceId: deviceId,
      client: _httpClient,
      appVersion: appVersion,
      licenseToken: trusted ? licenseToken : '',
      onLicenseToken: trusted
          ? (t) {
              licenseToken = t;
              unawaited(_secretWrite(_kLicenseToken, t));
            }
          : null,
    );
  }

  ConnectionKind get connectionKind {
    // A working route wins; re-pairing is requested only when nothing works.
    if (needsRepair && !isOnline) return ConnectionKind.needsPairing;
    if (!isOnline) return ConnectionKind.offline;
    return activeRoute == SyncRoute.lan
        ? ConnectionKind.lan
        : ConnectionKind.cloud;
  }

  /// One Uzbek line for the status indicator (route + queued count, or the licence/conflict message).
  String get connectionStatusLine {
    if ((lastFailure == SyncFailureKind.license ||
            lastFailure == SyncFailureKind.conflict) &&
        lastError != null) {
      return lastError!;
    }
    final base = connectionStatusText(
      kind: connectionKind,
      queued: outbox.length,
      repairRoute: repairRouteLabel,
    );
    final extra = <String>[
      // One route works, the other one needs re-pairing: say which.
      if (needsRepair && isOnline) '${repairRouteLabel!} qayta ulanishni talab qiladi',
      if (failedEvents.isNotEmpty) '${failedEvents.length} ta amal rad etildi',
    ];
    return extra.isEmpty ? base : '$base • ${extra.join(' • ')}';
  }

  /// Forgets the list of rejected events (the user has seen it).
  Future<void> clearFailedEvents() async {
    failedEvents = [];
    await _persistFailedEvents();
    notifyListeners();
  }

  /// Drops every queued event (used when the queue belongs to another shop).
  Future<void> discardOutbox() async {
    outbox = [];
    await _persistOutbox();
    await _clearEpochArchive();
    notifyListeners();
  }

  String get connectionModeLabel {
    final ver = connectedServerVersion != null
        ? ' • v$connectedServerVersion'
        : '';
    final useLan =
        activeRoute == SyncRoute.lan ||
        (activeRoute == SyncRoute.none &&
            cloudUrl.isEmpty &&
            lanUrl.isNotEmpty);
    if (useLan) {
      final uri = Uri.tryParse(lanUrl);
      return 'Lokal Wi-Fi (${uri?.host}:${uri?.port ?? 8080})$ver';
    }
    final host = Uri.tryParse(cloudUrl)?.host ?? '';
    return 'Bulut (${host.isEmpty ? 'pos.baribiz.uz' : host})$ver';
  }

  // Cafe dishes carry no stock value.
  int get warehouseCostValue => products.fold(
    0,
    (s, p) =>
        s +
        (p.trackStock && p.stockQty > 0 ? p.valueOf(p.stockQty, p.costPrice) : 0),
  );
  int get warehouseSaleValue => products.fold(
    0,
    (s, p) =>
        s +
        (p.trackStock && p.stockQty > 0 ? p.valueOf(p.stockQty, p.salePrice) : 0),
  );
  int get warehouseProjectedProfit => warehouseSaleValue - warehouseCostValue;

  Future<void> init({
    bool enableAutoSync = false,
    bool skipAuthForTest = false,
  }) async {
    _prefs = await SharedPreferences.getInstance();
    _enableLanDiscovery = enableAutoSync;

    final legacyUrl = _prefs?.getString(_kServerUrl);
    cloudUrl =
        _prefs?.getString(_kCloudUrl) ??
        ((legacyUrl != null && legacyUrl.isNotEmpty && !isLanUrl(legacyUrl))
            ? legacyUrl
            : defaultServerUrl);
    lanUrl =
        _prefs?.getString(_kLanUrl) ??
        ((legacyUrl != null && isLanUrl(legacyUrl)) ? legacyUrl : '');
    syncToken = await _secretRead(_kSyncToken) ?? syncToken;
    licenseToken = await _secretRead(_kLicenseToken) ?? '';
    deviceId = _prefs?.getString(_kDeviceId) ?? generateUniqueId('mob');
    await _prefs?.setString(_kDeviceId, deviceId);
    storeName = _prefs?.getString(_kStoreName) ?? storeName;
    ownerPhone = _prefs?.getString(_kOwnerPhone) ?? ownerPhone;
    omborPin = await _secretRead(_kOmborPin) ?? omborPin;
    auditorName = _prefs?.getString(_kAuditorName) ?? auditorName;
    shopActivated = _prefs?.getBool(_kShopActivated) ?? false;
    pinConfigured = _prefs?.getBool(_kPinConfigured) ?? false;
    isAuthenticated = skipAuthForTest;
    darkMode = _prefs?.getBool(_kDarkMode) ?? false;

    final rawTrusted = _prefs?.getString(_kTrustedHosts);
    var trusted = <String>{};
    if (rawTrusted != null) {
      try {
        trusted = (jsonDecode(rawTrusted) as List).map((e) => e.toString()).toSet();
      } catch (_) {}
    } else {
      // Upgrade: whatever the user already had configured was confirmed back then.
      trusted = {_hostOf(cloudUrl), _hostOf(lanUrl)}..remove('');
    }
    trusted.add(_hostOf(defaultServerUrl));
    _trustedHosts = trusted;
    await _prefs?.setString(_kTrustedHosts, jsonEncode(_trustedHosts.toList()));
    shopId = _prefs?.getString(_kShopId) ?? '';
    _pinFailures = _prefs?.getInt(_kPinFailures) ?? 0;
    _pinRounds = _prefs?.getInt(_kPinRounds) ?? 0;
    final lockMs = _prefs?.getInt(_kPinLockedUntil);
    _pinLockedUntil = lockMs == null
        ? null
        : DateTime.fromMillisecondsSinceEpoch(lockMs);

    _loadLocalData();
    if (outbox.isNotEmpty && outboxShopId.isEmpty) {
      // Queue written by an older version: it belongs to the shop the phone is paired with now.
      outboxShopId = currentShopId;
      await _persistOutbox();
    }
    notifyListeners();

    if (enableAutoSync) {
      WidgetsBinding.instance.addObserver(this);
      unawaited(syncAll(silent: true));
      _scheduleAutoSync();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) =>
      handleLifecycle(state);

  Future<void> clearAllLocalData() async {
    products = [];
    movements = [];
    outbox = [];
    failedEvents = [];
    recentSuppliers = [];
    await _prefs?.remove(_kRecentSuppliers);
    stocktake = null;
    _featuresCheckedAt = null;
    await _setShopFeatures(ShopFeatures.shop);
    await _setShopModules(BusinessModules.unknown);
    await _persistFailedEvents();
    await _persistStocktake();
    await _persistCatalog();
    await _persistMovements();
    await _persistOutbox();
    await _clearEpochArchive();
    notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    if (_enableLanDiscovery) WidgetsBinding.instance.removeObserver(this);
    _autoSyncTimer?.cancel();
    _httpClient.close();
    super.dispose();
  }

  /// Decodes a JSON list, skipping only the corrupt entries (counted in [skippedCorruptEntries]).
  List<T> _decodeEntries<T>(
    String? raw,
    T Function(Map<String, dynamic>) parse,
  ) {
    if (raw == null || raw.isEmpty) return [];
    final Object? decoded;
    try {
      decoded = jsonDecode(raw);
    } catch (_) {
      skippedCorruptEntries++;
      return [];
    }
    if (decoded is! List) {
      skippedCorruptEntries++;
      return [];
    }
    final out = <T>[];
    for (final e in decoded) {
      try {
        if (e is! Map<String, dynamic>) throw const FormatException('entry');
        out.add(parse(e));
      } catch (_) {
        skippedCorruptEntries++;
      }
    }
    return out;
  }

  void _loadLocalData() {
    skippedCorruptEntries = 0;
    products = _decodeEntries(
      _prefs?.getString(_kCatalog),
      Product.fromJson,
    ).where((p) => p.isActive).toList();
    final queue = decodeOutbox(
      _prefs?.getString(_kOutbox),
      legacyShop: _prefs?.getString(_kOutboxShop) ?? '',
    );
    // Growable copy: the snapshot default is a const (unmodifiable) list and the controller adds to the queue.
    outbox = List<PendingOutboxEvent>.of(queue.events);
    outboxShopId = queue.shop;
    skippedCorruptEntries += queue.skipped;
    final archive = decodeArchive(_prefs?.getString(_kEventArchive));
    eventArchive = List<ArchivedEvent>.of(archive.entries);
    eventArchiveShop = archive.shop;
    skippedCorruptEntries += archive.skipped;
    movements = _decodeEntries(
      _prefs?.getString(_kMovements),
      WarehouseMovement.fromJson,
    );
    failedEvents = _decodeEntries(
      _prefs?.getString(_kFailedEvents),
      FailedSyncEvent.fromJson,
    );
    recentSuppliers = _decodeSuppliers(_prefs?.getString(_kRecentSuppliers));
    if (skippedCorruptEntries > 0) {
      debugPrint('BariBiz: skipped $skippedCorruptEntries corrupt local entries');
    }

    final rawFeatures = _prefs?.getString(_kShopFeatures);
    shopFeatures = ShopFeatures.shop;
    if (rawFeatures != null && rawFeatures.isNotEmpty) {
      try {
        final decoded = jsonDecode(rawFeatures);
        if (decoded is Map<String, dynamic>) {
          shopFeatures = ShopFeatures.fromJson(decoded);
        }
      } catch (_) {}
    }

    final rawModules = _prefs?.getString(_kShopModules);
    businessModules = BusinessModules.unknown;
    if (rawModules != null && rawModules.isNotEmpty) {
      try {
        final decoded = jsonDecode(rawModules);
        if (decoded is Map<String, dynamic>) {
          businessModules = BusinessModules.fromJson(decoded);
        }
      } catch (_) {}
    }

    final rawStocktake = _prefs?.getString(_kStocktake);
    if (rawStocktake != null && rawStocktake.isNotEmpty) {
      try {
        final draft = StocktakeDraft.fromJson(
          jsonDecode(rawStocktake) as Map<String, dynamic>,
        );
        // A draft that was already queued (app killed during finish) must not be sent twice.
        final queued =
            outbox.any((e) => e.id == 'ev-${draft.id}') ||
            movements.any((m) => m.id == 'au-${draft.id}');
        if (!queued) stocktake = draft;
      } catch (_) {}
    }
  }

  List<String> _decodeSuppliers(String? raw) {
    if (raw == null || raw.isEmpty) return [];
    try {
      final d = jsonDecode(raw);
      if (d is! List) return [];
      var out = <String>[];
      // Stored most recent first; replaying oldest first keeps the order and the limit.
      for (final e in d.reversed) {
        if (e is String) out = rememberSupplier(out, e);
      }
      return out;
    } catch (_) {
      return [];
    }
  }

  /// Remembers [name] as the most recent supplier (the generic fallback is ignored).
  Future<void> rememberSupplierName(String name) async {
    final next = rememberSupplier(recentSuppliers, name);
    if (next.join('|') == recentSuppliers.join('|')) return;
    recentSuppliers = next;
    await _prefs?.setString(_kRecentSuppliers, jsonEncode(recentSuppliers));
  }

  Future<void> _persistCatalog() async {
    await _prefs?.setString(
      _kCatalog,
      jsonEncode(products.map((p) => p.toJson()).toList()),
    );
  }

  Future<void> _setShopFeatures(ShopFeatures f) async {
    shopFeatures = f;
    await _prefs?.setString(_kShopFeatures, jsonEncode(f.toJson()));
  }

  Future<void> _setShopModules(BusinessModules m) async {
    businessModules = m;
    await _prefs?.setString(_kShopModules, jsonEncode(m.toJson()));
  }

  Future<void> _persistFailedEvents() async {
    await _prefs?.setString(
      _kFailedEvents,
      jsonEncode(failedEvents.map((e) => e.toJson()).toList()),
    );
  }

  Future<void> _persistOutbox() async {
    // Tag the queue with the shop it was written for (cleared when it drains).
    if (outbox.isEmpty) {
      outboxShopId = '';
    } else if (outboxShopId.isEmpty) {
      outboxShopId = currentShopId;
    }
    // Events and their shop tag are ONE value: a crash can never leave them out of step.
    await _prefs?.setString(_kOutbox, encodeOutbox(outboxShopId, outbox));
  }

  Future<void> _persistEventArchive() async {
    if (eventArchive.isEmpty) eventArchiveShop = '';
    await _prefs?.setString(
      _kEventArchive,
      encodeArchive(eventArchiveShop, eventArchive),
    );
  }

  /// Forgets the accepted-events archive and the last seen server epoch (shop wiped / switched / queue
  /// cleared), so events never cross shops.
  Future<void> _clearEpochArchive() async {
    eventArchive = [];
    eventArchiveShop = '';
    await _prefs?.remove(_kEventArchive);
    await _prefs?.remove(_kDataEpoch);
  }

  Future<void> _persistMovements() async {
    await _prefs?.setString(
      _kMovements,
      jsonEncode(movements.take(150).map((e) => e.toJson()).toList()),
    );
  }

  Product? findExistingByBarcode(String rawCode) {
    final clean = rawCode.trim();
    if (clean.isEmpty) return null;
    for (final p in products) {
      if (p.barcode == clean ||
          (p.packBarcode != null && p.packBarcode == clean)) {
        return p;
      }
    }
    return null;
  }

  Future<void> updateSettings({
    required String newServerUrl,
    required String newSyncToken,
    required String newAuditorName,
    String? newStoreName,
    String? newOwnerPhone,
    String? newOmborPin,
    String? newLanUrl,
    String? newShopId,
  }) async {
    final tagBefore = outboxShopId;
    // Queued events keep the identity of the shop they were written for.
    if (outbox.isNotEmpty && outboxShopId.isEmpty) outboxShopId = currentShopId;
    final url = newServerUrl.trim();
    final oldCloud = cloudUrl;
    final oldLan = lanUrl;
    if (url.isNotEmpty) {
      if (isLanUrl(url)) {
        lanUrl = url;
      } else if (isPublicCloudHost(_hostOf(url))) {
        cloudUrl = url;
      }
    }
    if (newLanUrl != null) lanUrl = newLanUrl.trim();
    // Entering/confirming an address here is the user's decision to talk to that host.
    if (cloudUrl != oldCloud) {
      needsRepairCloud = false;
      await _trustUrl(cloudUrl);
    }
    if (lanUrl != oldLan) {
      needsRepairLan = false;
      await _trustUrl(lanUrl);
    }
    final oldToken = syncToken;
    syncToken = cleanToken(newSyncToken);
    if (newShopId != null) {
      shopId = newShopId.trim();
    } else if (syncToken != oldToken && syncToken.isNotEmpty) {
      // A token typed in by hand is not known to belong to the previous shop.
      shopId = '';
    }
    if (syncToken != oldToken) {
      // A new token deserves a fresh start: forget the 401 and the backoff.
      needsRepairCloud = false;
      needsRepairLan = false;
      lastFailure = null;
      _syncFailures = 0;
      _nextAttemptAt = null;
    }
    auditorName = newAuditorName.trim().isEmpty
        ? "Do'kon egasi"
        : newAuditorName.trim();
    if (newStoreName != null && newStoreName.trim().isNotEmpty) {
      storeName = newStoreName.trim();
      await _prefs?.setString(_kStoreName, storeName);
    }
    if (newOwnerPhone != null) {
      ownerPhone = newOwnerPhone.trim();
      await _prefs?.setString(_kOwnerPhone, ownerPhone);
    }
    if (newOmborPin != null &&
        RegExp(r'^\d{4}$').hasMatch(newOmborPin.trim())) {
      omborPin = newOmborPin.trim();
      await _secretWrite(_kOmborPin, omborPin);
    }
    await _prefs?.setString(_kServerUrl, serverUrl);
    await _prefs?.setString(_kCloudUrl, cloudUrl);
    await _prefs?.setString(_kLanUrl, lanUrl);
    await _secretWrite(_kSyncToken, syncToken);
    await _prefs?.setString(_kShopId, shopId);
    // A queue written under a legacy token-hash tag is adopted by the first verified shop id.
    if (outbox.isNotEmpty &&
        !isRealShopTag(outboxShopId) &&
        isRealShopTag(currentShopId)) {
      outboxShopId = currentShopId;
    }
    if (outboxShopId != tagBefore) await _persistOutbox();
    await _prefs?.setString(_kAuditorName, auditorName);
    notifyListeners();
  }

  Future<void> toggleDarkMode() async {
    darkMode = !darkMode;
    await _prefs?.setBool(_kDarkMode, darkMode);
    notifyListeners();
  }

  // =========================================================================
  // OMBOR & KIRIM OPERATIONS (100% Parity with Desktop POS SQLite Validation)
  // =========================================================================
}
