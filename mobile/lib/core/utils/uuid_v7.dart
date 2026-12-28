import 'dart:math';

final Random _rng = Random.secure();

/// RFC 9562 UUID version 7 (48-bit Unix ms timestamp + random), lower-case with dashes.
/// [now] is only for tests.
String generateUuidV7({DateTime? now}) {
  final ms = (now ?? DateTime.now()).toUtc().millisecondsSinceEpoch;
  final b = List<int>.generate(16, (_) => _rng.nextInt(256));
  // 48-bit big-endian timestamp. Shifts on int stay below 2^53, so this is safe on the web too.
  final hi = ms ~/ 0x100000000; // top 16 bits
  final lo = ms % 0x100000000; // low 32 bits
  b[0] = (hi >> 8) & 0xFF;
  b[1] = hi & 0xFF;
  b[2] = (lo >> 24) & 0xFF;
  b[3] = (lo >> 16) & 0xFF;
  b[4] = (lo >> 8) & 0xFF;
  b[5] = lo & 0xFF;
  b[6] = 0x70 | (b[6] & 0x0F); // version 7
  b[8] = 0x80 | (b[8] & 0x3F); // RFC variant
  final hex = b.map((e) => e.toRadixString(16).padLeft(2, '0')).join();
  return '${hex.substring(0, 8)}-${hex.substring(8, 12)}-${hex.substring(12, 16)}-'
      '${hex.substring(16, 20)}-${hex.substring(20)}';
}
