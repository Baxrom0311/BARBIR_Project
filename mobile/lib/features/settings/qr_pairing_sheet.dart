import 'package:flutter/material.dart';
import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../inventory/barcode_scanner_screen.dart';
import 'qr_actions.dart';

/// The user's answer to the pairing dialog.
class PairingDecision {
  const PairingDecision({this.discardQueued = false});

  /// Drop the queued events of the old shop before pairing (they are never sent to the new shop).
  final bool discardQueued;
}

/// Asks the user to confirm WHICH server a scanned QR code points to before the app connects and
/// starts sending its sales/stock data there (a malicious QR must never repoint the app silently).
/// Switching host/shop gets a stronger warning, and queued events of the old shop need an explicit decision.
/// Returns null when the user cancelled (or the QR is invalid: the controller then reports it).
Future<PairingDecision?> confirmPairingTarget(
  BuildContext context,
  String raw,
  AppController controller,
) async {
  final plan = controller.planPairing(raw);
  if (plan == null) return const PairingDecision();
  final cfg = plan.config;
  final host = plan.host.isEmpty ? cfg.serverUrl : plan.host;
  final warn = StringBuffer();
  if (plan.hostChanges || plan.shopChanges) {
    warn.write(
      "DIQQAT: boshqa server/do'konga o'tilmoqda. Eski kirish kaliti ishlatilmaydi.\n\n",
    );
  }
  if (plan.needsQueueDecision) {
    warn.write(
      "Navbatda ${plan.queued} ta yuborilmagan amal bor. Ular eski do'konniki: "
      "yangi do'konga yuborilmaydi va o'chiriladi.\n\n",
    );
  }
  final ok = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    builder: (ctx) => AlertDialog(
      title: Text(
        plan.hostChanges || plan.shopChanges
            ? "Server/do'konni almashtiramizmi?"
            : 'Ushbu POS\'ga ulanamizmi?',
      ),
      content: Text(
        '$warn'
        'Do\'kon: ${cfg.storeName ?? "Bari Biz!"}\nManzil: $host\n\n'
        'Faqat o\'zingizning kompyuteringizdagi QR-kodni tasdiqlang. '
        'Begona QR-kod ma\'lumotlaringizni boshqa serverga yuboradi.',
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(ctx).pop(false),
          child: const Text('Bekor qilish'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(ctx).pop(true),
          child: Text(
            plan.needsQueueDecision ? "Navbatni o'chirib ulanish" : 'Ulanish',
          ),
        ),
      ],
    ),
  );
  if (ok != true) return null;
  return PairingDecision(discardQueued: plan.needsQueueDecision);
}

/// Asks the user to confirm a POS found by Wi-Fi broadcast (any device can answer it).
Future<bool> confirmDiscoveredPos(BuildContext context, String host) async {
  final ok = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    builder: (ctx) => AlertDialog(
      title: const Text('Topilgan POS\'ga ulanamizmi?'),
      content: Text(
        'Manzil: $host\n\nFaqat o\'zingizning kassangiz bo\'lsa tasdiqlang. '
        'Begona qurilmaga kirish kaliti yuborilmasin.',
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(ctx).pop(false),
          child: const Text('Bekor qilish'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(ctx).pop(true),
          child: const Text('Ulanish'),
        ),
      ],
    ),
  );
  return ok ?? false;
}

/// Opens live camera to scan a Bari Biz! POS pairing QR code
/// (`baribiz://pair?url=...&token=...`) and immediately connects & syncs!
Future<void> openQrPairingFlow(
  BuildContext context,
  AppController controller,
) async {
  final raw = await Navigator.of(context).push<String>(
    MaterialPageRoute(
      builder: (_) => const BarcodeScannerScreen(
        title: 'QR-kod orqali ulanish',
        isPairingQr: true,
      ),
    ),
  );
  if (!context.mounted || raw == null || raw.trim().isEmpty) return;
  if (await handleLinkOrLoginQr(context, controller, raw)) return;
  if (!context.mounted) return;
  final decision = await confirmPairingTarget(context, raw, controller);
  if (decision == null || !context.mounted) return;

  final health = await controller.applyPairingCode(
    raw,
    confirmed: true,
    discardQueued: decision.discardQueued,
  );
  if (!context.mounted) return;

  ScaffoldMessenger.of(context).showSnackBar(
    SnackBar(
      backgroundColor:
          health.ok ? BariBizColors.kassaEmerald : BariBizColors.danger,
      content: Text(
        health.ok
            ? "POS tizimi bilan muvaffaqiyatli bog'landi ✓"
            : (health.error ?? "POS tizimiga ulanib bo'lmadi"),
      ),
    ),
  );
}
