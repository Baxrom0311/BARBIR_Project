import 'package:flutter/material.dart';

import '../../../core/services/ai_api.dart';
import '../../../core/state/app_controller.dart';
import '../../../core/theme/app_theme.dart';

const String kAiConsentTitle = 'AI xizmatiga yuborish';
const String kAiConsentBody =
    "Chek rasmi tashqi sun'iy intellekt xizmatiga (DeepSeek, serverlari O'zbekiston tashqarisida) "
    "yuboriladi va matn o'qish uchun ishlatiladi. Rasm bizning serverimizda saqlanmaydi. "
    "Rasmda odamlarning ismi, telefon raqami yoki karta ma'lumoti bo'lsa, ularni yopib qo'ying. "
    "Davom etish orqali shu ma'lumotni uzatishga rozilik bildirasiz. "
    "Rozilikni Sozlamalarda istalgan vaqt qaytarib olishingiz mumkin.";

String aiConsentDate(DateTime d) {
  final l = d.toLocal();
  String t(int n) => n.toString().padLeft(2, '0');
  return '${t(l.day)}.${t(l.month)}.${l.year}';
}

/// Shows the consent dialog; records consent on "ROZIMAN". Returns whether consent was given.
Future<bool> showAiConsentDialog(BuildContext context, AppController c) async {
  final ok = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    builder: (ctx) => AlertDialog(
      title: const Text(
        kAiConsentTitle,
        style: TextStyle(fontWeight: FontWeight.w900),
      ),
      content: const SingleChildScrollView(child: Text(kAiConsentBody)),
      actions: [
        TextButton(
          key: const Key('ai_consent_decline'),
          onPressed: () => Navigator.of(ctx).pop(false),
          child: const Text('BEKOR QILISH'),
        ),
        FilledButton(
          key: const Key('ai_consent_accept'),
          style: FilledButton.styleFrom(
            backgroundColor: BariBizColors.omborOrange,
            foregroundColor: Colors.white,
          ),
          onPressed: () => Navigator.of(ctx).pop(true),
          child: const Text('ROZIMAN'),
        ),
      ],
    ),
  );
  if (ok != true) return false;
  await c.grantAiConsent();
  return true;
}

/// True when consent for [kAiConsentVersion] exists, asking first if it does not.
Future<bool> ensureAiConsent(BuildContext context, AppController c) async {
  if (c.hasAiConsent) return true;
  return showAiConsentDialog(context, c);
}
