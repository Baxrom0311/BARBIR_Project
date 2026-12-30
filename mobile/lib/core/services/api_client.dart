import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:http/http.dart' as http;
import '../../models/business_modules.dart';
import '../../models/product.dart';
import '../../models/shop_features.dart';
import '../../models/sync_event.dart';
import '../../models/warehouse_movement.dart';
import 'sync_logic.dart';

/// Shown when `/health` answers 503 with `db_status: down`.
const String kServerDbDownMessage = 'server baza ishlamayapti';

class HealthInfo {
  const HealthInfo({
    required this.ok,
    required this.storage,
    required this.dbStatus,
    required this.uptimeSec,
    this.storeName,
    this.serverVersion,
    this.error,
    this.pendingHost,
    this.dataEpoch = '',
  });

  final bool ok;
  final String storage;
  final String dbStatus;
  final int uptimeSec;
  final String? storeName;
  final String? serverVersion;
  final String? error;

  /// Host waiting for the user's confirmation (`confirm_required` / `queue_decision`).
  final String? pendingHost;

  /// Server data epoch (`data_epoch` / `X-Data-Epoch`); '' from servers that do not send one.
  final String dataEpoch;
}

/// Header carrying the server data epoch on `/health` and push replies (same value as `data_epoch`).
const String kDataEpochHeader = 'X-Data-Epoch';

/// The data epoch of a reply: the body field, else the header ('' when neither is there).
String dataEpochOf(Object? body, Map<String, String> headers) {
  final fromBody = body is Map
      ? (body['data_epoch'] ?? '').toString().trim()
      : '';
  if (fromBody.isNotEmpty) return fromBody;
  return headerValue(headers, kDataEpochHeader) ?? '';
}

/// Ultra-lean HTTP client communicating directly with Desktop POS (`BariBiz.exe :8080`)
/// or optional Cloud Server for Ombor catalog, Kirim/Product push, and Movement history.
class BariBizApiClient {
  BariBizApiClient({
    required this.baseUrl,
    required this.syncToken,
    required this.deviceId,
    required this.client,
    this.licenseToken = '',
    this.onLicenseToken,
    this.appVersion = '',
  });

  /// Sent as `X-App-Version` (optional header, ignored by servers that do not know it).
  final String appVersion;

  /// Shop license token learned from the POS (sent to the cloud, which refuses unlicensed clients).
  final String licenseToken;
  final void Function(String token)? onLicenseToken;

  void _captureLicense(http.Response resp) {
    final t = resp.headers['x-license-token'];
    if (t != null && t.isNotEmpty && t != licenseToken) onLicenseToken?.call(t);
  }

  final String baseUrl;
  final String syncToken;
  final String deviceId;
  final http.Client client;

  String get _cleanBase => baseUrl.trim().replaceAll(RegExp(r'/+$'), '');

  Map<String, String> get _headers => {
    'Content-Type': 'application/json; charset=utf-8',
    'Accept': 'application/json',
    'X-Device-ID': deviceId,
    if (syncToken.trim().isNotEmpty) 'Authorization': 'Bearer ${syncToken.trim()}',
    if (licenseToken.isNotEmpty) 'X-License-Token': licenseToken,
    if (appVersion.isNotEmpty) 'X-App-Version': appVersion,
  };

  /// Runs [call], turning network-level errors into a transient [SyncException].
  Future<T> _guard<T>(Future<T> Function() call) async {
    try {
      return await call();
    } on SyncException {
      rethrow;
    } on TimeoutException {
      throw SyncException(
        SyncFailureKind.transient,
        failureMessage(SyncFailureKind.transient),
      );
    } on SocketException {
      throw SyncException(
        SyncFailureKind.transient,
        failureMessage(SyncFailureKind.transient),
      );
    } on http.ClientException {
      throw SyncException(
        SyncFailureKind.transient,
        failureMessage(SyncFailureKind.transient),
      );
    } on FormatException {
      throw SyncException(
        SyncFailureKind.transient,
        "Server noto'g'ri javob berdi — keyinroq qayta uriniladi",
      );
    }
  }

  /// Maps a non-200 status to the right failure kind (401/403 re-pair, 402 licence, 409 conflict, rest transient).
  SyncException _statusFailure(int status, {String? what, String? body}) {
    switch (status) {
      case 401:
        if (isSessionRevokedBody(body)) {
          return const SyncException(
            SyncFailureKind.reauth,
            kSessionRevokedMessage,
            sessionRevoked: true,
          );
        }
        return SyncException(
          SyncFailureKind.reauth,
          failureMessage(SyncFailureKind.reauth),
        );
      case 403:
        return SyncException(
          SyncFailureKind.reauth,
          failureMessage(SyncFailureKind.reauth),
        );
      case 402:
        return SyncException(
          SyncFailureKind.license,
          failureMessage(SyncFailureKind.license),
        );
      case 409:
        return SyncException(
          SyncFailureKind.conflict,
          failureMessage(SyncFailureKind.conflict),
        );
      default:
        return SyncException(
          SyncFailureKind.transient,
          '${what ?? 'Sinxronizatsiya xatosi'} (HTTP $status)',
        );
    }
  }

  Future<HealthInfo> checkHealth({
    Duration timeout = const Duration(seconds: 3),
  }) async {
    try {
      final resp = await client
          .get(Uri.parse('$_cleanBase/health'))
          .timeout(timeout);
      if (resp.statusCode == 200) {
        final data = jsonDecode(resp.body) as Map<String, dynamic>;
        final rawStore = (data['store_name'] ?? '').toString().trim();
        final rawVer = (data['version'] ?? '').toString().trim();
        return HealthInfo(
          ok: data['status'] == 'ok',
          storage: (data['storage'] ?? 'sqlite').toString(),
          dbStatus: (data['db_status'] ?? 'ok').toString(),
          uptimeSec: (data['uptime_sec'] as num?)?.toInt() ?? 0,
          storeName: rawStore.isEmpty ? null : rawStore,
          serverVersion: rawVer.isEmpty ? null : rawVer,
          dataEpoch: dataEpochOf(data, resp.headers),
        );
      }
      if (resp.statusCode == 503) {
        // The server is up but its database is not: say so instead of a generic failure.
        var dbStatus = 'down';
        try {
          final data = jsonDecode(resp.body);
          if (data is Map && data['db_status'] != null) {
            dbStatus = data['db_status'].toString();
          }
        } on Object {
          // not JSON: still a 503 from the health endpoint
        }
        return HealthInfo(
          ok: false,
          storage: '-',
          dbStatus: dbStatus,
          uptimeSec: 0,
          error: dbStatus == 'down'
              ? kServerDbDownMessage
              : 'Server vaqtincha ishlamayapti (HTTP 503)',
        );
      }
      return HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'error',
        uptimeSec: 0,
        error: 'HTTP ${resp.statusCode}',
      );
    } catch (e) {
      final raw = e.toString();
      String friendly;
      if (raw.contains('TimeoutException')) {
        friendly =
            "POS javob bermadi — kompyuter va telefon bitta Wi-Fi'da hamda POS ochiq ekanini tekshiring";
      } else if (raw.contains('Failed host lookup') ||
          raw.contains('No address associated')) {
        friendly =
            "POS topilmadi — QR-kodni skanerlang yoki 'Wi-Fi'dan POS topish' tugmasini bosing";
      } else if (raw.contains('Connection refused')) {
        friendly =
            "Kompyuterda Bari Biz! POS ilovasi ochiq ekanini tekshiring";
      } else {
        friendly = "POS'ga ulanib bo'lmadi — bitta Wi-Fi tarmog'ini tekshiring";
      }
      return HealthInfo(
        ok: false,
        storage: '-',
        dbStatus: 'offline',
        uptimeSec: 0,
        error: friendly,
      );
    }
  }

  Future<List<Product>> fetchProducts({String query = '', int limit = 2000}) async =>
      (await fetchCatalogPage(query: query, limit: limit)).products;

  /// One `GET /products` page with the response header `X-Next-Cursor` (null when absent = last page).
  Future<CatalogPage> fetchCatalogPage({
    String query = '',
    int limit = 2000,
    String? after,
  }) async {
    final uri = Uri.parse('$_cleanBase/api/v1/products').replace(
      queryParameters: {
        if (query.trim().isNotEmpty) 'q': query.trim(),
        'limit': limit.toString(),
        if (after != null && after.isNotEmpty) 'after': after,
      },
    );
    return _guard(() async {
      final resp = await client
          .get(uri, headers: _headers)
          .timeout(const Duration(seconds: 7));
      _captureLicense(resp);
      if (resp.statusCode != 200) {
        throw _statusFailure(
          resp.statusCode,
          what: "Omborni yuklab bo'lmadi",
          body: resp.body,
        );
      }
      final decoded = jsonDecode(resp.body);
      if (decoded is! List) {
        throw const FormatException('products');
      }
      return CatalogPage(
        decoded
            .whereType<Map<String, dynamic>>()
            .map(Product.fromJson)
            .toList(),
        nextCursor: headerValue(resp.headers, 'x-next-cursor'),
      );
    });
  }

  /// The whole catalog. `GET /products` has no paging and the cloud caps one answer at 200 products, so a
  /// full-looking page is verified against `GET /restore/snapshot?section=products` (keyset paging, 500
  /// per page). [CatalogPull.complete] is false when the list may still be cut short, so the caller can
  /// keep what it already has instead of dropping products.
  Future<CatalogPull> fetchCatalog() async {
    final firstPage = await fetchCatalogPage(limit: 2000);
    final first = firstPage.products;
    if (firstPage.nextCursor != null) {
      final paged = await _followCursor(firstPage);
      if (paged != null) return CatalogPull(paged, complete: true);
      // Paging broke half way (error, repeated cursor, too many pages): try the snapshot, else keep partial.
      final snap = await _fetchProductSnapshot();
      if (snap != null) return CatalogPull(snap, complete: true);
      return CatalogPull(first, complete: false);
    }
    if (first.length < kCatalogPageCap) {
      return CatalogPull(first, complete: true);
    }
    final all = await _fetchProductSnapshot();
    if (all != null) {
      // The snapshot has no expiry fields: keep those from the first page where we have them.
      final byId = {for (final p in first) p.id: p};
      return CatalogPull([for (final p in all) byId[p.id] ?? p], complete: true);
    }
    // Snapshot unavailable (LAN POS / old server). A list that stops exactly at a known cap may be cut.
    final maybeCut = first.length == kCatalogPageCap || first.length >= 2000;
    return CatalogPull(first, complete: !maybeCut);
  }

  /// Follows `X-Next-Cursor` from [firstPage] until it is absent. Rows are de-duplicated by id. Null when
  /// a page fails, a cursor repeats or 200 pages pass (the caller then falls back).
  Future<List<Product>?> _followCursor(CatalogPage firstPage) async {
    final byId = <String, Product>{};
    for (final p in firstPage.products) {
      byId[p.id] = p;
    }
    final seen = <String>{};
    var cursor = firstPage.nextCursor;
    for (var page = 1; page < 200; page++) {
      if (cursor == null) return byId.values.toList();
      if (!seen.add(cursor)) return null;
      try {
        final next = await fetchCatalogPage(limit: 2000, after: cursor);
        for (final p in next.products) {
          byId[p.id] = p;
        }
        cursor = next.nextCursor;
      } on Object {
        return null;
      }
    }
    return cursor == null ? byId.values.toList() : null;
  }

  /// Every product through the restore snapshot, or null when it is unavailable or fails half way.
  Future<List<Product>?> _fetchProductSnapshot() async {
    final out = <Product>[];
    var cursor = '';
    try {
      for (var page = 0; page < 200; page++) {
        final uri = Uri.parse('$_cleanBase/api/v1/restore/snapshot').replace(
          queryParameters: {
            'section': 'products',
            'limit': '500',
            if (cursor.isNotEmpty) 'cursor': cursor,
          },
        );
        final resp = await client
            .get(uri, headers: _headers)
            .timeout(const Duration(seconds: 10));
        _captureLicense(resp);
        if (resp.statusCode != 200) return null;
        final data = jsonDecode(resp.body);
        if (data is! Map<String, dynamic>) return null;
        final items = data['items'];
        if (items is! List) return null;
        out.addAll(
          items.whereType<Map<String, dynamic>>().map(Product.fromJson),
        );
        final more = data['more'] == true;
        final next = (data['next_cursor'] ?? '').toString();
        if (!more) return out;
        if (next.isEmpty || next == cursor) return null;
        cursor = next;
      }
    } catch (_) {
      return null;
    }
    return null;
  }

  Future<List<WarehouseMovement>> fetchMovements({int limit = 80}) async {
    final uri = Uri.parse(
      '$_cleanBase/api/v1/movements',
    ).replace(queryParameters: {'limit': limit.toString()});
    final resp = await client
        .get(uri, headers: _headers)
        .timeout(const Duration(seconds: 5));
    _captureLicense(resp);
    if (resp.statusCode != 200) {
      return const [];
    }
    final decoded = jsonDecode(resp.body);
    if (decoded is! List) return const [];
    return decoded
        .whereType<Map<String, dynamic>>()
        .map(
          (e) => WarehouseMovement.fromJson(
            e,
            defaultSynced: true,
          ),
        )
        .toList();
  }

  /// Cafe mode profile from `GET /api/v1/shop/features`. Returns null when the server does not offer it
  /// (old cloud, the kassa's Wi-Fi server: 404/501) or on any error: the caller keeps its cached value.
  Future<ShopFeatures?> fetchShopFeatures() async {
    try {
      final resp = await client
          .get(Uri.parse('$_cleanBase/api/v1/shop/features'), headers: _headers)
          .timeout(const Duration(seconds: 5));
      _captureLicense(resp);
      if (resp.statusCode != 200) return null;
      final decoded = jsonDecode(resp.body);
      if (decoded is! Map<String, dynamic>) return null;
      return ShopFeatures.fromJson(decoded);
    } catch (_) {
      return null;
    }
  }

  /// Business type and modules from `GET /api/v1/shop/modules`. Null when the server does not offer it (old
  /// cloud / kassa) or on any error: the caller keeps its cached value.
  Future<BusinessModules?> fetchShopModules() async {
    try {
      final resp = await client
          .get(Uri.parse('$_cleanBase/api/v1/shop/modules'), headers: _headers)
          .timeout(const Duration(seconds: 5));
      _captureLicense(resp);
      if (resp.statusCode != 200) return null;
      final decoded = jsonDecode(resp.body);
      if (decoded is! Map<String, dynamic>) return null;
      return BusinessModules.fromJson(decoded);
    } catch (_) {
      return null;
    }
  }

  /// Ids the server accepted (see [pushSyncResult] for the rejected ones too).
  Future<List<String>> pushSyncEvents(List<PendingOutboxEvent> events) async =>
      (await pushSyncResult(events)).accepted;

  Future<PushResult> pushSyncResult(List<PendingOutboxEvent> events) async {
    if (events.isEmpty) return const PushResult();
    final resp = await _guard(
      () => client
          .post(
            Uri.parse('$_cleanBase/api/v1/sync/push'),
            headers: _headers,
            body: jsonEncode({
              'device_id': deviceId,
              'events': events.map((e) => e.toJson()).toList(),
            }),
          )
          .timeout(const Duration(seconds: 10)),
    );
    _captureLicense(resp);
    if (resp.statusCode != 200) {
      throw _statusFailure(resp.statusCode, body: resp.body);
    }
    // Only ids the server explicitly acknowledged count as accepted or rejected. A missing, malformed or
    // empty response means "nothing handled": events stay in the outbox and are retried later.
    try {
      final data = jsonDecode(resp.body);
      if (data is! Map<String, dynamic>) return const PushResult();
      final epoch = dataEpochOf(data, resp.headers);
      final sent = events.map((e) => e.id).toSet();
      final rawRejected = data['rejected_ids'];
      final rejected = rawRejected is List
          ? rawRejected.map((e) => e.toString()).where(sent.contains).toSet()
          : <String>{};
      final rawAccepted = data['accepted_ids'];
      final accepted = rawAccepted is List
          ? rawAccepted
                .map((e) => e.toString())
                .where((id) => sent.contains(id) && !rejected.contains(id))
                .toList()
          : <String>[];
      return PushResult(
        accepted: accepted,
        rejected: rejected.toList(),
        dataEpoch: epoch,
      );
    } catch (_) {
      return const PushResult();
    }
  }
}

/// One page of `GET /products`: the rows plus the `X-Next-Cursor` response header (null on the last page).
class CatalogPage {
  const CatalogPage(this.products, {this.nextCursor});
  final List<Product> products;
  final String? nextCursor;
}

/// Case-insensitive response header lookup (null when absent or empty).
String? headerValue(Map<String, String> headers, String name) {
  final want = name.toLowerCase();
  for (final e in headers.entries) {
    if (e.key.toLowerCase() == want) {
      final v = e.value.trim();
      return v.isEmpty ? null : v;
    }
  }
  return null;
}

/// The catalog the server answered with. [complete] = nothing is known to be missing, so the caller may
/// treat absent products as removed.
class CatalogPull {
  const CatalogPull(this.products, {required this.complete});
  final List<Product> products;
  final bool complete;
}

/// `GET /products` answers at most this many products per call on the cloud (docs/API.md).
const int kCatalogPageCap = 200;

/// Outcome of one push: ids stored by the server and ids it refused for good (`rejected_ids`).
class PushResult {
  const PushResult({
    this.accepted = const [],
    this.rejected = const [],
    this.dataEpoch = '',
  });
  final List<String> accepted;
  final List<String> rejected;

  /// Server data epoch of the reply ('' when not sent).
  final String dataEpoch;

  bool get handledNothing => accepted.isEmpty && rejected.isEmpty;
}
