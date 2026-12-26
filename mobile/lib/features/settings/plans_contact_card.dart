import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Same facts as the website (baribiz.uz): plans (no prices yet) and contact. Keep in sync with web/src/config.ts
/// and web/src/i18n/uz.ts. Nothing here sells or charges anything.
const String kContactPhone = '+998935580311';
const String kContactPhoneDisplay = '+998 93 558 03 11';
const String kContactTelegram = '@Baxrom0311';

class PlanInfo {
  const PlanInfo(this.name, this.tag, this.points, {this.current = false});
  final String name;
  final String tag;
  final List<String> points;
  final bool current;
}

const List<PlanInfo> kPlans = [
  PlanInfo('Bepul', 'Hozir mavjud', [
    'Savdo (offline kassa)',
    'Ombor va kirim',
    'Qarz daftari',
    'Telefon ilova',
  ], current: true),
  PlanInfo('Biznes', 'Tez orada', ['Hisobotlar', 'Mahsulot tahlili']),
  PlanInfo('AI', 'Qisman, kengaytirilmoqda', [
    'Chekdan kirim (AI)',
    "To'liq AI nazorat (kengaytirilmoqda)",
  ]),
];

class PlansContactCard extends StatelessWidget {
  const PlansContactCard({super.key});

  Future<void> _copy(BuildContext context, String text, String what) async {
    await Clipboard.setData(ClipboardData(text: text));
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text('$what nusxalandi'), duration: const Duration(seconds: 2)),
    );
  }

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Tariflar va obunalar',
              style: TextStyle(fontSize: 15, fontWeight: FontWeight.w900),
            ),
            const SizedBox(height: 8),
            for (final p in kPlans)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Text(
                          p.name,
                          style: const TextStyle(
                            fontSize: 14,
                            fontWeight: FontWeight.w800,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Text(
                          p.tag,
                          style: TextStyle(
                            fontSize: 11.5,
                            fontWeight: FontWeight.w700,
                            color: p.current ? Colors.green : muted,
                          ),
                        ),
                      ],
                    ),
                    for (final x in p.points)
                      Text('• $x', style: TextStyle(fontSize: 12.5, color: muted)),
                  ],
                ),
              ),
            Text(
              "Pullik tariflar narxi hali e'lon qilinmagan. Hozir asosiy POS bepul. Batafsil: baribiz.uz",
              style: TextStyle(fontSize: 11.5, color: muted),
            ),
            const Divider(height: 22),
            const Text(
              'Biz bilan aloqa',
              style: TextStyle(fontSize: 15, fontWeight: FontWeight.w900),
            ),
            const SizedBox(height: 4),
            ListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              leading: const Icon(Icons.phone_rounded),
              title: const Text(kContactPhoneDisplay),
              trailing: const Icon(Icons.copy_rounded, size: 18),
              onTap: () => _copy(context, kContactPhone, 'Telefon raqami'),
            ),
            ListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              leading: const Icon(Icons.send_rounded),
              title: const Text(kContactTelegram),
              trailing: const Icon(Icons.copy_rounded, size: 18),
              onTap: () => _copy(context, kContactTelegram, 'Telegram'),
            ),
          ],
        ),
      ),
    );
  }
}
