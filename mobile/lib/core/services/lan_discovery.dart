import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/foundation.dart';

/// Result of LAN UDP Auto-Discovery (`BARIBIZ_DISCOVER` -> `BariBiz.exe` on port 45880).
class DiscoveredPos {
  const DiscoveredPos({
    required this.serverUrl,
    required this.ip,
    required this.port,
    required this.storeName,
    this.syncToken,
    this.version,
  });

  final String serverUrl;
  final String ip;
  final int port;
  final String storeName;
  final String? syncToken;
  final String? version;
}

/// Collects global `255.255.255.255` PLUS every active Wi-Fi IPv4 `/24` directed broadcast
/// (e.g. `192.168.1.255`, `192.168.0.255`, `10.0.0.255`) so Samsung, Xiaomi, Redmi, and
/// strict Wi-Fi routers NEVER drop the discovery packet!
Future<List<InternetAddress>> _buildBroadcastTargets() async {
  final targets = <String, InternetAddress>{
    '255.255.255.255': InternetAddress('255.255.255.255'),
  };
  try {
    final interfaces = await NetworkInterface.list(
      type: InternetAddressType.IPv4,
      includeLoopback: false,
    );
    for (final iface in interfaces) {
      for (final addr in iface.addresses) {
        final parts = addr.address.split('.');
        if (parts.length == 4) {
          final subnetBroadcast = '${parts[0]}.${parts[1]}.${parts[2]}.255';
          targets[subnetBroadcast] = InternetAddress(subnetBroadcast);
        }
      }
    }
  } catch (_) {}
  return targets.values.toList();
}

/// Broadcasts `BARIBIZ_DISCOVER` on local Wi-Fi (UDP port 45880) so Mobile finds
/// the shop's Bari Biz! Desktop POS automatically in < 1 second even when PC IP changes
/// or without scanning a QR code!
Future<DiscoveredPos?> discoverLocalPos({
  Duration timeout = const Duration(milliseconds: 1800),
}) async {
  if (kIsWeb) return null;
  RawDatagramSocket? socket;
  try {
    socket = await RawDatagramSocket.bind(InternetAddress.anyIPv4, 0);
    socket.broadcastEnabled = true;

    final completer = Completer<DiscoveredPos?>();
    late final StreamSubscription<RawSocketEvent> sub;
    sub = socket.listen((event) {
      if (event != RawSocketEvent.read || completer.isCompleted) return;
      final dg = socket?.receive();
      if (dg == null) return;
      try {
        final raw = utf8.decode(dg.data).trim();
        final data = jsonDecode(raw);
        if (data is Map<String, dynamic> &&
            data['service'] == 'baribiz-pos') {
          final port = (data['port'] as num?)?.toInt() ?? 8080;
          final ip = dg.address.address;
          final store = (data['store'] ?? 'Bari Biz!').toString().trim();
          final token = (data['token'] ?? '').toString().trim();
          final version = (data['version'] ?? '').toString().trim();
          completer.complete(
            DiscoveredPos(
              serverUrl: 'http://$ip:$port',
              ip: ip,
              port: port,
              storeName: store.isEmpty ? 'Bari Biz!' : store,
              syncToken: token.isEmpty ? null : token,
              version: version.isEmpty ? null : version,
            ),
          );
        }
      } catch (_) {}
    });

    final payload = utf8.encode('BARIBIZ_DISCOVER');
    final targets = await _buildBroadcastTargets();

    void sendBurst() {
      if (completer.isCompleted) return;
      for (final target in targets) {
        try {
          socket?.send(payload, target, 45880);
        } catch (_) {}
      }
    }

    sendBurst();
    final retry1 = Timer(const Duration(milliseconds: 300), sendBurst);
    final retry2 = Timer(const Duration(milliseconds: 700), sendBurst);

    final result = await completer.future.timeout(
      timeout,
      onTimeout: () => null,
    );
    retry1.cancel();
    retry2.cancel();
    await sub.cancel();
    return result;
  } catch (_) {
    return null;
  } finally {
    socket?.close();
  }
}
