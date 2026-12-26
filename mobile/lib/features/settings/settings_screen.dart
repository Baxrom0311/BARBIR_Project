import 'package:flutter/material.dart';
import '../../core/services/sync_logic.dart';
import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../warehouse/receipt/ai_consent_dialog.dart';
import 'devices_screen.dart';
import 'plans_contact_card.dart';
import 'qr_pairing_sheet.dart';

/// Production Release Settings Screen:
/// Zero developer clutter (no exposed Server URL, SYNC_TOKEN, or demo-reset controls).
/// Shop owners see only POS connection status + 1-tap QR pairing, Store profile, and Theme.
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({
    super.key,
    required this.controller,
    this.embedded = false,
  });

  final AppController controller;
  final bool embedded;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  late final TextEditingController _storeCtrl;
  late final TextEditingController _auditorCtrl;
  late final TextEditingController _phoneCtrl;
  late final TextEditingController _waiterCtrl;
  int _versionTapCount = 0;

  @override
  void initState() {
    super.initState();
    final c = widget.controller;
    _storeCtrl = TextEditingController(text: c.storeName);
    _auditorCtrl = TextEditingController(text: c.auditorName);
    _waiterCtrl = TextEditingController(text: c.waiterName);
    _phoneCtrl = TextEditingController(
      text: c.ownerPhone.isEmpty ? '+998 ' : formatUzPhone(c.ownerPhone),
    );
  }

  @override
  void dispose() {
    _storeCtrl.dispose();
    _auditorCtrl.dispose();
    _phoneCtrl.dispose();
    _waiterCtrl.dispose();
    super.dispose();
  }

  Future<void> _scanQr() async {
    await openQrPairingFlow(context, widget.controller);
    if (!mounted) return;
    setState(() {
      _storeCtrl.text = widget.controller.storeName;
    });
  }

  Future<void> _saveProfile() async {
    final c = widget.controller;
    final cleanPhone = formatUzPhone(_phoneCtrl.text);
    if (_phoneCtrl.text.trim().isNotEmpty &&
        _phoneCtrl.text.trim() != '+998' &&
        !isValidUzPhone(cleanPhone)) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          backgroundColor: BariBizColors.danger,
          content: Text(
            "Telefon raqami noto'g'ri! Namuna: +998 90 123 45 67",
          ),
        ),
      );
      return;
    }
    await c.updateSettings(
      newServerUrl: c.serverUrl,
      newSyncToken: c.syncToken,
      newAuditorName: _auditorCtrl.text,
      newStoreName: _storeCtrl.text,
      newOwnerPhone: isValidUzPhone(cleanPhone) ? cleanPhone : '',
    );
    if (c.shopFeatures.showsWaiter) await c.setWaiterName(_waiterCtrl.text);
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        backgroundColor: BariBizColors.kassaEmerald,
        content: Text('Profil sozlamalari saqlandi ✓'),
      ),
    );
  }

  Future<void> _syncNow() async {
    final ok = await widget.controller.syncAll();
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        backgroundColor:
            ok ? BariBizColors.kassaEmerald : BariBizColors.omborOrange,
        content: Text(
          ok
              ? 'POS bilan muvaffaqiyatli sinxronlandi ✓'
              : 'Oflayn rejim — internet ulansa avtomatik sinxronlanadi',
        ),
      ),
    );
  }

  Future<void> _onVersionTap() async {
    _versionTapCount++;
    if (_versionTapCount < 7) return;
    _versionTapCount = 0;
    final c = widget.controller;
    final urlCtrl = TextEditingController(text: c.serverUrl);
    final tokCtrl = TextEditingController(text: c.syncToken);
    final saved = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text(
          'Texnik xizmat (Admin)',
          style: TextStyle(fontSize: 16, fontWeight: FontWeight.w800),
        ),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: urlCtrl,
              decoration: const InputDecoration(
                labelText: 'Server manzili',
                isDense: true,
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: tokCtrl,
              obscureText: true,
              decoration: const InputDecoration(
                labelText: 'Kirish kaliti',
                isDense: true,
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Bekor qilish'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: BariBizColors.omborOrange,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('Saqlash'),
          ),
        ],
      ),
    );
    if (saved == true && mounted) {
      await c.updateSettings(
        newServerUrl: urlCtrl.text,
        newSyncToken: tokCtrl.text,
        newAuditorName: c.auditorName,
      );
      await c.syncAll();
    }
    urlCtrl.dispose();
    tokCtrl.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    return AnimatedBuilder(
      animation: c,
      builder: (context, _) {
        return Scaffold(
          appBar: AppBar(
            automaticallyImplyLeading: !widget.embedded,
            toolbarHeight: 54,
            title: Text(
              widget.embedded ? 'POS Ulash va Sozlamalar' : 'Sozlamalar',
              style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w900),
            ),
          ),
          body: ListView(
            padding: const EdgeInsets.fromLTRB(14, 10, 14, 24),
            children: [
              // 1. Seamless POS Connection Card (Zero technical URL/token clutter)
              Container(
                padding: const EdgeInsets.all(16),
                decoration: BoxDecoration(
                  color: BariBizColors.obsidian,
                  borderRadius: BorderRadius.circular(18),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Row(
                      children: [
                        Container(
                          width: 10,
                          height: 10,
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color: c.isOnline
                                ? BariBizColors.kassaEmerald
                                : BariBizColors.omborOrange,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            c.isOnline
                                ? (c.connectionKind == ConnectionKind.lan
                                      ? 'Kassa bilan Wi-Fi orqali ulangan'
                                      : 'Server bilan ulangan')
                                : (c.needsRepair
                                      ? 'Qayta ulanish kerak'
                                      : 'Oflayn rejim (avto-sinxron)'),
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 15,
                              fontWeight: FontWeight.w800,
                            ),
                          ),
                        ),
                        if (c.isSyncing)
                          const SizedBox(
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(
                              strokeWidth: 2,
                              color: BariBizColors.kassaEmerald,
                            ),
                          ),
                      ],
                    ),
                    const SizedBox(height: 6),
                    Text(
                      c.outbox.isEmpty && c.isOnline
                          ? (c.lastSyncInfo != null
                              ? '${c.connectionModeLabel} • ${c.lastSyncInfo}'
                              : c.connectionModeLabel)
                          : c.connectionStatusLine,
                      style: const TextStyle(
                        color: Color(0xFF94A3B8),
                        fontSize: 12,
                      ),
                    ),
                    const SizedBox(height: 14),
                    Row(
                      children: [
                        Expanded(
                          flex: 3,
                          child: FilledButton.icon(
                            style: FilledButton.styleFrom(
                              backgroundColor: BariBizColors.kassaEmerald,
                              foregroundColor: Colors.white,
                              minimumSize: const Size.fromHeight(44),
                              padding: const EdgeInsets.symmetric(horizontal: 10),
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.circular(12),
                              ),
                            ),
                            onPressed: _scanQr,
                            icon: const Icon(Icons.qr_code_2_rounded, size: 19),
                            label: const Text(
                              'QR ULASH',
                              maxLines: 1,
                              style: TextStyle(
                                fontSize: 13,
                                fontWeight: FontWeight.w900,
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          flex: 2,
                          child: OutlinedButton.icon(
                            style: OutlinedButton.styleFrom(
                              backgroundColor: const Color(0xFF1C2029),
                              foregroundColor: Colors.white,
                              disabledForegroundColor: const Color(0xFF94A3B8),
                              side: const BorderSide(color: Color(0xFF334155)),
                              minimumSize: const Size.fromHeight(44),
                              padding: const EdgeInsets.symmetric(horizontal: 10),
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.circular(12),
                              ),
                            ),
                            onPressed: c.isSyncing ? null : _syncNow,
                            icon: const Icon(Icons.sync_rounded, size: 18),
                            label: const Text(
                              'Sinxron',
                              maxLines: 1,
                              style: TextStyle(
                                fontSize: 12.5,
                                fontWeight: FontWeight.w800,
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        backgroundColor: const Color(0xFF161A22),
                        foregroundColor: BariBizColors.omborOrange,
                        side: BorderSide(
                          color: BariBizColors.omborOrange.withValues(alpha: 0.5),
                        ),
                        minimumSize: const Size.fromHeight(40),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(12),
                        ),
                      ),
                      onPressed: c.isSyncing
                          ? null
                          : () async {
                              var res = await c.autoDiscoverLocalPos();
                              if (!context.mounted) return;
                              if (res.dbStatus == 'confirm_required') {
                                final yes = await confirmDiscoveredPos(
                                  context,
                                  res.pendingHost ?? '',
                                );
                                if (!context.mounted) return;
                                if (yes) {
                                  res = await c.autoDiscoverLocalPos(
                                    confirmed: true,
                                  );
                                  if (!context.mounted) return;
                                }
                              }
                              ScaffoldMessenger.of(context).showSnackBar(
                                SnackBar(
                                  backgroundColor: res.ok
                                      ? BariBizColors.kassaEmerald
                                      : BariBizColors.danger,
                                  content: Text(
                                    res.ok
                                        ? "Lokal Wi-Fi POS topildi va ulandi ✓"
                                        : (res.error ?? "POS topilmadi"),
                                  ),
                                ),
                              );
                            },
                      icon: const Icon(Icons.wifi_find_rounded, size: 18),
                      label: const Text(
                        "Wi-Fi'dan POS topish (Avto)",
                        style: TextStyle(
                          fontSize: 12.5,
                          fontWeight: FontWeight.w800,
                        ),
                      ),
                    ),
                    if (c.failedEvents.isNotEmpty) ...[
                      const SizedBox(height: 8),
                      Row(
                        children: [
                          Expanded(
                            child: Text(
                              'Server rad etgan amallar: ${c.failedEvents.length} ta',
                              key: const Key('failed-events-count'),
                              style: const TextStyle(
                                color: Color(0xFFFCA5A5),
                                fontSize: 12,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                          TextButton(
                            key: const Key('failed-events-clear'),
                            onPressed: c.clearFailedEvents,
                            child: const Text('Tozalash'),
                          ),
                        ],
                      ),
                    ],
                    if (c.outboxIsForeign) ...[
                      const SizedBox(height: 8),
                      Row(
                        children: [
                          const Expanded(
                            child: Text(
                              "Navbatdagi amallar boshqa do'konniki",
                              style: TextStyle(
                                color: Color(0xFFFCA5A5),
                                fontSize: 12,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                          TextButton(
                            key: const Key('foreign-outbox-clear'),
                            onPressed: c.discardOutbox,
                            child: const Text("O'chirish"),
                          ),
                        ],
                      ),
                    ],
                    if (!c.isOnline && c.lastError != null) ...[
                      const SizedBox(height: 8),
                      Text(
                        c.lastError!,
                        style: const TextStyle(
                          color: Color(0xFFFCA5A5),
                          fontSize: 11.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 2. Store & Staff Profile Card
              Card(
                margin: EdgeInsets.zero,
                child: Padding(
                  padding: const EdgeInsets.all(14),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      const Text(
                        "Do'kon va Mas'ul profili",
                        style: TextStyle(
                          fontSize: 14,
                          fontWeight: FontWeight.w900,
                        ),
                      ),
                      const SizedBox(height: 12),
                      TextField(
                        controller: _storeCtrl,
                        decoration: const InputDecoration(
                          labelText: "Do'kon nomi",
                          prefixIcon: Icon(Icons.storefront_outlined, size: 20),
                          isDense: true,
                        ),
                      ),
                      const SizedBox(height: 10),
                      TextField(
                        controller: _auditorCtrl,
                        decoration: const InputDecoration(
                          labelText: "Mas'ul / Omborchi ismi",
                          prefixIcon: Icon(Icons.person_outline_rounded, size: 20),
                          isDense: true,
                        ),
                      ),
                      if (c.shopFeatures.showsWaiter) ...[
                        const SizedBox(height: 10),
                        TextField(
                          key: const Key('waiter_name_field'),
                          controller: _waiterCtrl,
                          textCapitalization: TextCapitalization.words,
                          decoration: const InputDecoration(
                            labelText: 'Ofitsiant ismi (buyurtmalarda)',
                            prefixIcon: Icon(Icons.room_service_outlined, size: 20),
                            isDense: true,
                          ),
                        ),
                      ],
                      const SizedBox(height: 10),
                      TextField(
                        controller: _phoneCtrl,
                        keyboardType: TextInputType.phone,
                        inputFormatters: const [UzPhoneInputFormatter()],
                        decoration: const InputDecoration(
                          labelText: 'Telefon raqami',
                          hintText: '+998 90 123 45 67',
                          prefixIcon: Icon(Icons.phone_outlined, size: 20),
                          isDense: true,
                        ),
                      ),
                      const SizedBox(height: 12),
                      FilledButton(
                        style: FilledButton.styleFrom(
                          backgroundColor: BariBizColors.omborOrange,
                          foregroundColor: Colors.white,
                          minimumSize: const Size.fromHeight(44),
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(12),
                          ),
                        ),
                        onPressed: _saveProfile,
                        child: const Text(
                          'Profilni saqlash',
                          style: TextStyle(fontWeight: FontWeight.w800),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 12),

              const PlansContactCard(),
              const SizedBox(height: 12),

              // 3. Appearance & About Card
              Card(
                margin: EdgeInsets.zero,
                clipBehavior: Clip.antiAlias,
                child: Column(
                  children: [
                    SwitchListTile(
                      activeThumbColor: Colors.white,
                      activeTrackColor: BariBizColors.omborOrange,
                      title: const Text(
                        'Tungi rejim (Dark Mode)',
                        style: TextStyle(
                          fontSize: 14,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      value: c.darkMode,
                      onChanged: (_) => c.toggleDarkMode(),
                    ),
                    if (c.isCafeMode) ...[
                      const Divider(height: 1),
                      ListTile(
                        key: const Key('business_type_tile'),
                        leading: const Icon(
                          Icons.restaurant_menu_rounded,
                          color: BariBizColors.omborOrange,
                        ),
                        title: Text(
                          'Biznes turi: ${c.shopFeatures.businessTypeLabel}',
                          style: const TextStyle(
                            fontSize: 14,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        subtitle: const Text(
                          "Kassadagi sozlamalarda o'zgartiriladi",
                          style: TextStyle(fontSize: 11.5),
                        ),
                      ),
                    ],
                    const Divider(height: 1),
                    SwitchListTile(
                      key: const Key('ai_consent_switch'),
                      activeThumbColor: Colors.white,
                      activeTrackColor: BariBizColors.omborOrange,
                      title: const Text(
                        'AI chekdan kirim roziligi',
                        style: TextStyle(
                          fontSize: 14,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      subtitle: Text(
                        c.hasAiConsent
                            ? 'Berilgan: ${aiConsentDate(c.aiConsent!.at)}'
                            : 'Berilmagan',
                        style: const TextStyle(fontSize: 11.5),
                      ),
                      value: c.hasAiConsent,
                      onChanged: (on) async {
                        if (on) {
                          await showAiConsentDialog(context, c);
                        } else {
                          await c.revokeAiConsent();
                        }
                      },
                    ),
                    if (c.hasAiConsent)
                      Align(
                        alignment: Alignment.centerRight,
                        child: TextButton(
                          key: const Key('ai_consent_revoke'),
                          onPressed: c.revokeAiConsent,
                          child: const Text('Rozilikni qaytarib olish'),
                        ),
                      ),
                    if (c.canApproveLogin) ...[
                      const Divider(height: 1),
                      ListTile(
                        leading: const Icon(
                          Icons.devices_rounded,
                          color: BariBizColors.omborOrange,
                        ),
                        title: const Text(
                          'Qurilmalar',
                          style: TextStyle(
                            fontSize: 14,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        subtitle: const Text(
                          "Ulangan qurilmalarni ko'rish va uzish",
                          style: TextStyle(fontSize: 11.5),
                        ),
                        onTap: () => Navigator.of(context).push(
                          MaterialPageRoute(
                            builder: (_) => DevicesScreen(controller: c),
                          ),
                        ),
                      ),
                    ],
                    const Divider(height: 1),
                    ListTile(
                      leading: const Icon(
                        Icons.lock_outline_rounded,
                        color: BariBizColors.omborOrange,
                      ),
                      title: const Text(
                        'Ilovani qulflash (PIN)',
                        style: TextStyle(
                          fontSize: 14,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      subtitle: const Text(
                        "Tezkor PIN-kod ekraniga o'tish",
                        style: TextStyle(fontSize: 11.5),
                      ),
                      onTap: () {
                        if (!widget.embedded) {
                          Navigator.of(context).pop();
                        }
                        c.lockApp();
                      },
                    ),
                    const Divider(height: 1),
                    ListTile(
                      leading: const Icon(
                        Icons.delete_sweep_outlined,
                        color: BariBizColors.danger,
                      ),
                      title: const Text(
                        'Lokal bazani nolga tushirish',
                        style: TextStyle(
                          fontSize: 14,
                          fontWeight: FontWeight.w700,
                          color: BariBizColors.danger,
                        ),
                      ),
                      subtitle: const Text(
                        'Telefondagi barcha mahsulot va tarixni tozalash',
                        style: TextStyle(fontSize: 11.5),
                      ),
                      onTap: () async {
                        final confirm = await showDialog<bool>(
                          context: context,
                          builder: (ctx) => AlertDialog(
                            title: const Text('Bazani nolga tushirish'),
                            content: const Text(
                              'Telefondagi barcha mahsulotlar, harakatlar va inventar tarixi o\'chiriladi. Davom etasizmi?',
                            ),
                            actions: [
                              TextButton(
                                onPressed: () => Navigator.of(ctx).pop(false),
                                child: const Text('Bekor'),
                              ),
                              FilledButton(
                                style: FilledButton.styleFrom(
                                  backgroundColor: BariBizColors.danger,
                                ),
                                onPressed: () => Navigator.of(ctx).pop(true),
                                child: const Text('Tozalash'),
                              ),
                            ],
                          ),
                        );
                        if (confirm == true && context.mounted) {
                          await c.clearAllLocalData();
                          if (context.mounted) {
                            ScaffoldMessenger.of(context).showSnackBar(
                              const SnackBar(
                                backgroundColor: BariBizColors.kassaEmerald,
                                content: Text(
                                  'Lokal baza tozalandi — 0 ta tovar ✓',
                                ),
                              ),
                            );
                          }
                        }
                      },
                    ),
                    const Divider(height: 1),
                    ListTile(
                      onTap: _onVersionTap,
                      leading: const Icon(
                        Icons.verified_outlined,
                        color: BariBizColors.kassaEmerald,
                      ),
                      title: const Text(
                        'Bari Biz! Mobil',
                        style: TextStyle(
                          fontSize: 14,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      subtitle: const Text(
                        'Versiya ${AppController.appVersion} • Oflayn + Wi-Fi POS sinxron',
                        style: TextStyle(fontSize: 12),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}
