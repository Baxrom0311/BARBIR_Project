import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/services/device_api.dart';
import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/pairing_parser.dart';
import 'qr_pairing_sheet.dart';

/// Message for a failed claim / QR call.
String deviceApiMessage(DeviceApiError e) {
  switch (e) {
    case DeviceApiError.invalidOrExpired:
      return "Kod noto'g'ri yoki muddati tugagan. Yangi QR-kod oling.";
    case DeviceApiError.tooManyRequests:
      return "Juda ko'p urinish. Birozdan keyin qayta urining.";
    case DeviceApiError.matchFailed:
      return "Raqam noto'g'ri. Qurilma ekranidagi raqamni qayta tekshiring.";
    case DeviceApiError.shopUnavailable:
      return "Do'kon hozir mavjud emas (litsenziya tekshiring).";
    case DeviceApiError.sessionRevoked:
      return 'Bu qurilma uzildi. Qayta kiring.';
    case DeviceApiError.unauthorized:
      return 'Kirish ruxsati yo\'q. Qayta kiring.';
    case DeviceApiError.network:
      return "Serverga ulanib bo'lmadi. Internetni tekshiring.";
    case DeviceApiError.badServer:
    case DeviceApiError.badResponse:
      return "Server xatosi. Keyinroq qayta urining.";
  }
}

void _snack(BuildContext context, String text, {bool error = false}) {
  ScaffoldMessenger.of(context).showSnackBar(
    SnackBar(
      backgroundColor: error
          ? BariBizColors.danger
          : BariBizColors.kassaEmerald,
      content: Text(text),
    ),
  );
}

/// Handles the rotating `baribiz://link` / `baribiz://login` QR codes. Returns false when [raw] is some
/// other code (the caller then runs the old `baribiz://pair` flow); true when it was fully handled here.
Future<bool> handleLinkOrLoginQr(
  BuildContext context,
  AppController c,
  String raw,
) async {
  final action = parseQrAction(raw);
  if (action == null) return false;
  if (action.kind == QrActionKind.login) {
    if (!c.canApproveLogin) {
      _snack(context, "Avval o'zingiz tizimga kiring", error: true);
      return true;
    }
    await _approveLogin(context, c, action);
  } else {
    await _claimLink(context, c, action);
  }
  return true;
}

Future<void> _claimLink(
  BuildContext context,
  AppController c,
  QrAction action,
) async {
  final res = await c.claimLink(action);
  if (!context.mounted) return;
  final shop = res.value;
  if (!res.ok || shop == null) {
    _snack(context, deviceApiMessage(res.error!), error: true);
    return;
  }
  final name = shop.storeName.isEmpty ? "Do'kon" : shop.storeName;
  final go = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    builder: (ctx) => AlertDialog(
      title: Text('Ulandi: $name'),
      content: const Text('Shu do\'kon bilan ishlashni boshlaymizmi?'),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(ctx).pop(false),
          child: const Text('Bekor qilish'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(ctx).pop(true),
          child: const Text('Davom etish'),
        ),
      ],
    ),
  );
  if (go != true) {
    await c.discardClaimedShop(shop); // do not leave an unused session behind
    return;
  }
  if (!context.mounted) return;
  // SAME guarded path as the QR pairing / login (confirm_required, queue_decision).
  var health = await c.activateShopFromLogin(shop);
  if (!context.mounted) return;
  if (health.dbStatus == 'confirm_required' ||
      health.dbStatus == 'queue_decision') {
    final decision = await confirmPairingTarget(context, shop.pairingUri, c);
    if (decision == null) {
      await c.discardClaimedShop(shop);
      return;
    }
    if (!context.mounted) return;
    health = await c.activateShopFromLogin(
      shop,
      confirmed: true,
      discardQueued: decision.discardQueued,
    );
    if (!context.mounted) return;
  }
  if (c.shopActivated) {
    _snack(context, 'Ulandi: $name');
  } else {
    _snack(context, health.error ?? "Do'konga ulanib bo'lmadi", error: true);
  }
}

Future<void> _approveLogin(
  BuildContext context,
  AppController c,
  QrAction action,
) async {
  final info = await c.loadQrRequest(action.code);
  if (!context.mounted) return;
  final req = info.value;
  if (!info.ok || req == null) {
    _snack(context, deviceApiMessage(info.error!), error: true);
    return;
  }
  final storeName = await showModalBottomSheet<String>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (_) =>
        QrApprovalSheet(controller: c, code: action.code, info: req),
  );
  if (!context.mounted || storeName == null) return;
  if (storeName.isEmpty) {
    _snack(context, 'Rad etildi');
  } else {
    _snack(context, '$storeName ga ulandi');
  }
}

/// Approval sheet for a QR login request. Pops the store name on approval, '' on denial.
class QrApprovalSheet extends StatefulWidget {
  const QrApprovalSheet({
    super.key,
    required this.controller,
    required this.code,
    required this.info,
  });

  final AppController controller;
  final String code;
  final QrRequestInfo info;

  @override
  State<QrApprovalSheet> createState() => _QrApprovalSheetState();
}

class _QrApprovalSheetState extends State<QrApprovalSheet> {
  final _matchCtrl = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _matchCtrl.dispose();
    super.dispose();
  }

  Future<void> _answer(bool approve) async {
    if (_busy) return;
    final match = _matchCtrl.text.trim();
    if (approve && match.length != 2) {
      setState(() => _error = 'Qurilma ekranidagi 2 xonali raqamni kiriting');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    final r = await widget.controller.answerQr(
      widget.code,
      approve: approve,
      match: match,
    );
    if (!mounted) return;
    if (r.ok) {
      Navigator.of(context).pop(approve ? (r.value ?? '') : '');
      return;
    }
    final err = r.error!;
    if (err == DeviceApiError.sessionRevoked) {
      Navigator.of(context).pop();
      return;
    }
    if (err == DeviceApiError.invalidOrExpired) {
      // Expired, already answered, or killed after 3 wrong numbers.
      setState(() {
        _busy = false;
        _error = "So'rov muddati tugagan yoki bekor qilingan. Qurilmada yangi QR-kod oling.";
      });
      return;
    }
    setState(() {
      _busy = false;
      _error = err == DeviceApiError.matchFailed
          ? "Raqam noto'g'ri. Qayta tekshiring: bir necha xato urinishdan so'ng so'rov bekor qilinadi."
          : deviceApiMessage(err);
      if (err == DeviceApiError.matchFailed) _matchCtrl.clear();
    });
  }

  @override
  Widget build(BuildContext context) {
    final i = widget.info;
    final kind = i.deviceKind == 'pos'
        ? 'Kassa (POS)'
        : i.deviceKind == 'phone'
        ? 'Telefon'
        : i.deviceKind;
    return Padding(
      padding: EdgeInsets.fromLTRB(
        20,
        0,
        20,
        MediaQuery.of(context).viewInsets.bottom + 20,
      ),
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const Text(
              'Qurilma kirishni so\'ramoqda',
              style: TextStyle(fontSize: 17, fontWeight: FontWeight.w900),
            ),
            const SizedBox(height: 10),
            Text(
              i.deviceName.isEmpty ? 'Noma\'lum qurilma' : i.deviceName,
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w800),
            ),
            Text(
              '$kind  •  IP: ${i.ip}  •  ${i.requestedSecondsAgo} soniya oldin'
              '${i.deviceIdTail.isEmpty ? '' : '  •  ID …${i.deviceIdTail}'}',
              style: const TextStyle(fontSize: 12.5),
            ),
            const SizedBox(height: 12),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: BariBizColors.danger.withValues(alpha: 0.12),
                borderRadius: BorderRadius.circular(10),
                border: Border.all(
                  color: BariBizColors.danger.withValues(alpha: 0.4),
                ),
              ),
              child: const Text(
                "Bu qurilmani o'zingiz ochdingizmi? Notanish bo'lsa RAD ETING",
                style: TextStyle(
                  fontSize: 15,
                  fontWeight: FontWeight.w900,
                  color: BariBizColors.danger,
                ),
              ),
            ),
            const SizedBox(height: 14),
            TextField(
              controller: _matchCtrl,
              enabled: !_busy,
              keyboardType: TextInputType.number,
              maxLength: 2,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              textAlign: TextAlign.center,
              style: const TextStyle(
                fontSize: 28,
                fontWeight: FontWeight.w900,
                letterSpacing: 6,
              ),
              decoration: const InputDecoration(
                labelText: 'Qurilma ekranidagi raqamni kiriting',
                counterText: '',
              ),
            ),
            if (_error != null) ...[
              const SizedBox(height: 8),
              Text(
                _error!,
                style: const TextStyle(
                  color: BariBizColors.danger,
                  fontWeight: FontWeight.w700,
                  fontSize: 12.5,
                ),
              ),
            ],
            const SizedBox(height: 14),
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.kassaEmerald,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(48),
              ),
              onPressed: _busy ? null : () => _answer(true),
              child: const Text('RUXSAT BERISH'),
            ),
            const SizedBox(height: 8),
            OutlinedButton(
              style: OutlinedButton.styleFrom(
                foregroundColor: BariBizColors.danger,
                minimumSize: const Size.fromHeight(48),
              ),
              onPressed: _busy ? null : () => _answer(false),
              child: const Text('RAD ETISH'),
            ),
          ],
        ),
      ),
    );
  }
}
