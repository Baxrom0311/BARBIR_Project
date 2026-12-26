import 'dart:io' show Platform;

import 'package:device_info_plus/device_info_plus.dart';

/// Kind sent to the server for this app.
const String kDeviceKind = 'phone';

const String _fallbackName = 'Telefon';

/// "samsung" + "SM-A155F" -> "Samsung SM-A155F". The model is not repeated when it already starts with
/// the manufacturer. Capped at 60 chars (server limit).
String formatDeviceName({String? manufacturer, String? model}) {
  final man = (manufacturer ?? '').trim();
  final mod = (model ?? '').trim();
  final cap = man.isEmpty
      ? ''
      : man[0].toUpperCase() + man.substring(1).toLowerCase();
  var out = mod;
  if (cap.isNotEmpty && !mod.toLowerCase().startsWith(man.toLowerCase())) {
    out = mod.isEmpty ? cap : '$cap $mod';
  }
  out = out.trim();
  if (out.isEmpty) return _fallbackName;
  return out.length > 60 ? out.substring(0, 60) : out;
}

/// iOS: the user's device name when set, with the hardware id (`iPhone15,2`) for clarity.
String formatIosDeviceName({String? name, String? machine}) {
  final n = (name ?? '').trim();
  final m = (machine ?? '').trim();
  var out = n.isEmpty ? m : (m.isEmpty ? n : '$n ($m)');
  if (out.isEmpty) out = _fallbackName;
  return out.length > 60 ? out.substring(0, 60) : out;
}

/// Reads the friendly device name from the platform; never throws.
Future<String> resolveDeviceName() async {
  try {
    final plugin = DeviceInfoPlugin();
    if (Platform.isAndroid) {
      final a = await plugin.androidInfo;
      return formatDeviceName(manufacturer: a.manufacturer, model: a.model);
    }
    if (Platform.isIOS) {
      final i = await plugin.iosInfo;
      return formatIosDeviceName(name: i.name, machine: i.utsname.machine);
    }
  } on Object {
    // fall through
  }
  return _fallbackName;
}
