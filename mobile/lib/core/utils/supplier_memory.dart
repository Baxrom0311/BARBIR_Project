/// Remembers the suppliers used on this phone (most recent first). Pure functions (unit-tested).

const int kMaxRecentSuppliers = 5;

/// The fallback name the intake uses when nobody typed a supplier. It is never worth remembering.
const String kGenericSupplier = "Umumiy ta'minotchi";

String _norm(String s) => s.trim().replaceAll(RegExp(r'\s+'), ' ');

/// [recent] with [name] moved to the front (case-insensitive de-duplication, at most
/// [kMaxRecentSuppliers] entries). An empty name or the generic fallback changes nothing.
List<String> rememberSupplier(List<String> recent, String name) {
  final clean = _norm(name);
  if (clean.isEmpty || clean.toLowerCase() == kGenericSupplier.toLowerCase()) {
    return List<String>.of(recent);
  }
  final key = clean.toLowerCase();
  final out = <String>[clean];
  for (final r in recent) {
    final n = _norm(r);
    if (n.isEmpty || n.toLowerCase() == key) continue;
    out.add(n);
    if (out.length >= kMaxRecentSuppliers) break;
  }
  return out;
}

/// The supplier a new delivery starts with: the most recent one, or the generic fallback.
String initialSupplier(List<String> recent) =>
    recent.isEmpty ? kGenericSupplier : recent.first;
