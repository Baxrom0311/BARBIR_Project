import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/services/login_api.dart';
import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../inventory/barcode_scanner_screen.dart';
import '../settings/qr_pairing_sheet.dart'
    show confirmPairingTarget, confirmDiscoveredPos;
import '../settings/qr_actions.dart' show handleLinkOrLoginQr;

/// Unified 3-Stage Mobile Security Login Screen (mirrors Desktop POS 1-to-1):
/// - Stage 0: First-time shop activation (1-tap POS QR scan OR Name + `+998 XX XXX XX XX` + Password)
/// - Stage 1: Create & confirm personal 4-digit Security PIN
/// - Stage 2: Returning quick 4-digit PIN unlock
class MobileLoginScreen extends StatefulWidget {
  const MobileLoginScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<MobileLoginScreen> createState() => _MobileLoginScreenState();
}

class _MobileLoginScreenState extends State<MobileLoginScreen> {
  late final TextEditingController _phoneCtrl;
  final TextEditingController _passCtrl = TextEditingController();
  final TextEditingController _serverCtrl = TextEditingController(
    text: kDefaultLoginBaseUrl,
  );

  bool _obscurePass = true;
  bool _busy = false;
  bool _showServer = false;
  String? _errorText;

  // Stage 1 & 2 PIN state
  String _pinBuffer = '';
  String _pinFirstEntry = '';
  bool _pinConfirmStep = false;

  @override
  void initState() {
    super.initState();
    final c = widget.controller;
    _phoneCtrl = TextEditingController(
      text: c.ownerPhone.isEmpty ? '+998 ' : formatUzPhone(c.ownerPhone),
    );
  }

  @override
  void dispose() {
    _serverCtrl.dispose();
    _phoneCtrl.dispose();
    _passCtrl.dispose();
    super.dispose();
  }

  Future<void> _activateViaQr() async {
    FocusManager.instance.primaryFocus?.unfocus();
    final raw = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        builder: (_) => const BarcodeScannerScreen(
          title: 'QR-kod orqali ulanish',
          isPairingQr: true,
        ),
      ),
    );
    if (!mounted || raw == null || raw.trim().isEmpty) return;
    if (await handleLinkOrLoginQr(context, widget.controller, raw)) return;
    if (!mounted) return;
    final decision = await confirmPairingTarget(
      context,
      raw,
      widget.controller,
    );
    if (decision == null || !mounted) return;

    setState(() {
      _busy = true;
      _errorText = null;
    });
    final health = await widget.controller.activateShopViaQr(
      raw,
      confirmed: true,
      discardQueued: decision.discardQueued,
    );
    if (!mounted) return;

    setState(() {
      _busy = false;
      _pinBuffer = '';
      _pinFirstEntry = '';
      _pinConfirmStep = false;
      if (!widget.controller.shopActivated) {
        _errorText = health.error ?? "Noto'g'ri QR-kod";
      }
    });

    if (widget.controller.shopActivated) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          backgroundColor: BariBizColors.kassaEmerald,
          content: Text(
            health.ok
                ? "POS bilan ulandi ✓ Endi 4 raqamli PIN-kod yarating"
                : "QR saqlandi ✓ Endi 4 raqamli PIN-kod yarating",
          ),
        ),
      );
    }
  }

  Future<void> _autoFindLocalPos() async {
    if (_busy) return;
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() {
      _busy = true;
      _errorText = null;
    });
    var health = await widget.controller.autoDiscoverLocalPos(
      activateShop: true,
    );
    if (!mounted) return;
    if (health.dbStatus == 'confirm_required') {
      final yes = await confirmDiscoveredPos(context, health.pendingHost ?? '');
      if (!mounted) return;
      if (yes) {
        health = await widget.controller.autoDiscoverLocalPos(
          activateShop: true,
          confirmed: true,
        );
        if (!mounted) return;
      }
    }
    setState(() {
      _busy = false;
      _pinBuffer = '';
      _pinFirstEntry = '';
      _pinConfirmStep = false;
      if (!health.ok) {
        _errorText = health.error ?? "Wi-Fi'da POS topilmadi";
      }
    });
    if (health.ok) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          backgroundColor: BariBizColors.kassaEmerald,
          content: Text(
            "Lokal Wi-Fi POS topildi va ulandi ✓ Endi PIN yarating",
          ),
        ),
      );
    }
  }

  Future<void> _submitPasswordLogin() async {
    if (_busy) return;
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() {
      _busy = true;
      _errorText = null;
    });
    final c = widget.controller;
    final res = await c.loginWithPassword(
      phone: _phoneCtrl.text,
      password: _passCtrl.text,
      baseUrl: _serverCtrl.text.trim().isEmpty
          ? kDefaultLoginBaseUrl
          : _serverCtrl.text,
    );
    if (!mounted) return;
    _passCtrl.clear(); // never keep the password after an attempt
    if (!res.ok) {
      setState(() {
        _busy = false;
        _errorText = res.message;
      });
      return;
    }
    LoginShop? shop = res.shops.length == 1 ? res.shops.first : null;
    if (shop == null) {
      setState(() => _busy = false);
      shop = await _chooseShop(res.shops);
      if (shop == null || !mounted) return;
      setState(() => _busy = true);
    }
    var health = await c.activateShopFromLogin(shop);
    if (!mounted) return;
    if (health.dbStatus == 'confirm_required' ||
        health.dbStatus == 'queue_decision') {
      // Same guards as the QR flow: ask the user, then re-apply with the decision.
      final decision = await confirmPairingTarget(context, shop.pairingUri, c);
      if (!mounted) return;
      if (decision != null) {
        health = await c.activateShopFromLogin(
          shop,
          confirmed: true,
          discardQueued: decision.discardQueued,
        );
        if (!mounted) return;
      }
    }
    setState(() {
      _busy = false;
      _pinBuffer = '';
      _pinFirstEntry = '';
      _pinConfirmStep = false;
      if (!c.shopActivated) {
        _errorText = health.error ?? "Do'konga ulanib bo'lmadi";
      }
    });
    if (c.shopActivated) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          backgroundColor: BariBizColors.kassaEmerald,
          content: Text("Do'kon ulandi ✓ Endi 4 raqamli PIN-kod yarating"),
        ),
      );
    }
  }

  Future<LoginShop?> _chooseShop(List<LoginShop> shops) {
    return showModalBottomSheet<LoginShop>(
      context: context,
      showDragHandle: true,
      builder: (ctx) => SafeArea(
        child: ListView(
          shrinkWrap: true,
          children: [
            const Padding(
              padding: EdgeInsets.fromLTRB(20, 0, 20, 8),
              child: Text(
                "Do'konni tanlang",
                style: TextStyle(fontSize: 16, fontWeight: FontWeight.w900),
              ),
            ),
            for (final s in shops)
              ListTile(
                leading: const Icon(Icons.storefront_outlined),
                title: Text(s.storeName.isEmpty ? "Do'kon" : s.storeName),
                subtitle: s.shopId.isEmpty
                    ? null
                    : Text('ID: …${s.shopIdTail}'),
                onTap: () => Navigator.of(ctx).pop(s),
              ),
          ],
        ),
      ),
    );
  }

  Future<void> _onPinDigit(String digit) async {
    if (_pinBuffer.length >= 4) return;
    HapticFeedback.lightImpact();
    setState(() {
      _pinBuffer += digit;
      _errorText = null;
    });

    if (_pinBuffer.length < 4) return;

    final entered = _pinBuffer;
    final stage = widget.controller.authStage;

    if (stage == 1) {
      if (!_pinConfirmStep) {
        setState(() {
          _pinFirstEntry = entered;
          _pinBuffer = '';
          _pinConfirmStep = true;
        });
      } else if (entered == _pinFirstEntry) {
        HapticFeedback.mediumImpact();
        await widget.controller.saveSecurityPin(entered);
      } else {
        HapticFeedback.heavyImpact();
        setState(() {
          _pinBuffer = '';
          _pinFirstEntry = '';
          _pinConfirmStep = false;
          _errorText = "PIN-kodlar mos kelmadi! Qaytadan yarating.";
        });
      }
    } else if (stage == 2) {
      final ok = widget.controller.unlockWithPin(entered);
      if (ok) {
        HapticFeedback.mediumImpact();
      } else {
        HapticFeedback.heavyImpact();
        setState(() {
          _pinBuffer = '';
          final wait = widget.controller.pinLockRemainingSeconds;
          _errorText = wait > 0
              ? "Juda ko'p noto'g'ri urinish! $wait soniyadan keyin qayta urining."
              : "Noto'g'ri PIN-kod! Qayta urinib ko'ring.";
        });
      }
    }
  }

  void _onPinBackspace() {
    if (_pinBuffer.isEmpty) return;
    HapticFeedback.selectionClick();
    setState(() {
      _pinBuffer = _pinBuffer.substring(0, _pinBuffer.length - 1);
      _errorText = null;
    });
  }

  void _onPinClear() {
    HapticFeedback.selectionClick();
    setState(() {
      _pinBuffer = '';
      _errorText = null;
    });
  }

  Future<void> _switchToLogin() async {
    setState(() {
      _pinBuffer = '';
      _pinFirstEntry = '';
      _pinConfirmStep = false;
      _errorText = null;
      _passCtrl.clear();
    });
    await widget.controller.switchAccountToLogin();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    if (c.loginNotice != null) {
      _errorText = c.loginNotice; // e.g. "Bu qurilma uzildi. Qayta kiring."
      c.loginNotice = null;
    }
    final stage = c.authStage;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final cardBg = isDark ? const Color(0xFF141418) : Colors.white;
    final borderCol = isDark
        ? BariBizColors.darkBorder
        : BariBizColors.lightBorder;
    final accent = stage == 1
        ? BariBizColors.omborOrange
        : BariBizColors.kassaEmerald;

    return Scaffold(
      backgroundColor: isDark
          ? const Color(0xFF0A0A0D)
          : const Color(0xFFF4F6F9),
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 16),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 420),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  // Brand Header
                  Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      Container(
                        width: 44,
                        height: 44,
                        decoration: BoxDecoration(
                          color: BariBizColors.obsidian,
                          borderRadius: BorderRadius.circular(13),
                          border: Border.all(
                            color: accent.withValues(alpha: 0.55),
                            width: 1.5,
                          ),
                        ),
                        child: Icon(
                          Icons.auto_awesome_rounded,
                          color: accent,
                          size: 24,
                        ),
                      ),
                      const SizedBox(width: 10),
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          RichText(
                            text: TextSpan(
                              style: TextStyle(
                                fontSize: 22,
                                fontWeight: FontWeight.w900,
                                color: isDark
                                    ? Colors.white
                                    : BariBizColors.obsidian,
                              ),
                              children: [
                                const TextSpan(text: 'BARI BIZ'),
                                TextSpan(
                                  text: '!',
                                  style: TextStyle(color: accent),
                                ),
                              ],
                            ),
                          ),
                          Text(
                            'OMBOR VA NAZORAT TIZIMI',
                            style: TextStyle(
                              fontSize: 9.5,
                              fontWeight: FontWeight.w800,
                              letterSpacing: 0.8,
                              color: Theme.of(context)
                                  .colorScheme
                                  .onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                  const SizedBox(height: 18),

                  // Main Card
                  Container(
                    padding: const EdgeInsets.fromLTRB(20, 22, 20, 20),
                    decoration: BoxDecoration(
                      color: cardBg,
                      borderRadius: BorderRadius.circular(22),
                      border: Border.all(color: borderCol, width: 1.2),
                      boxShadow: [
                        BoxShadow(
                          color: Colors.black.withValues(
                            alpha: isDark ? 0.35 : 0.06,
                          ),
                          blurRadius: 24,
                          offset: const Offset(0, 8),
                        ),
                      ],
                    ),
                    child: stage == 0
                        ? _buildStage0Activation(context)
                        : _buildStagePin(context, stage, accent),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildStage0Activation(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
            decoration: BoxDecoration(
              color: BariBizColors.kassaEmerald.withValues(alpha: 0.14),
              borderRadius: BorderRadius.circular(12),
              border: Border.all(
                color: BariBizColors.kassaEmerald.withValues(alpha: 0.4),
              ),
            ),
            child: const Text(
              "1-QADAM • DO'KONNI FAOLLASHTIRISH",
              style: TextStyle(
                fontSize: 10,
                fontWeight: FontWeight.w800,
                color: BariBizColors.kassaEmerald,
              ),
            ),
          ),
        ),
        const SizedBox(height: 10),
        const Text(
          'Tizimga birinchi kirish',
          style: TextStyle(fontSize: 21, fontWeight: FontWeight.w900),
        ),
        const SizedBox(height: 4),
        Text(
          "Kompyuterdagi POS QR-kodini skanerlang yoki do'kon ma'lumotlari bilan kiring — keyin faqat 4 raqamli PIN bilan kirasiz.",
          style: TextStyle(fontSize: 12, color: muted, height: 1.35),
        ),
        const SizedBox(height: 14),

        // 1-Tap POS QR Activation
        FilledButton.icon(
          style: FilledButton.styleFrom(
            backgroundColor: BariBizColors.obsidian,
            foregroundColor: Colors.white,
            minimumSize: const Size.fromHeight(48),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(14),
              side: BorderSide(
                color: BariBizColors.kassaEmerald.withValues(alpha: 0.65),
              ),
            ),
          ),
          onPressed: _busy ? null : _activateViaQr,
          icon: const Icon(
            Icons.qr_code_scanner_rounded,
            color: BariBizColors.kassaEmerald,
          ),
          label: const Text(
            'POS QR-KODINI SKANERLASH',
            style: TextStyle(fontSize: 13, fontWeight: FontWeight.w900),
          ),
        ),
        const SizedBox(height: 8),
        OutlinedButton.icon(
          style: OutlinedButton.styleFrom(
            foregroundColor: BariBizColors.omborOrange,
            side: BorderSide(
              color: BariBizColors.omborOrange.withValues(alpha: 0.6),
            ),
            minimumSize: const Size.fromHeight(44),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(14),
            ),
          ),
          onPressed: _busy ? null : _autoFindLocalPos,
          icon: const Icon(Icons.wifi_find_rounded, size: 19),
          label: const Text(
            "Wi-Fi orqali POS'ni avtomatik topish",
            style: TextStyle(fontSize: 12.5, fontWeight: FontWeight.w800),
          ),
        ),

        const SizedBox(height: 14),
        Row(
          children: [
            const Expanded(child: Divider()),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 10),
              child: Text(
                'yoki parol orqali',
                style: TextStyle(
                  fontSize: 11.5,
                  fontWeight: FontWeight.w600,
                  color: muted,
                ),
              ),
            ),
            const Expanded(child: Divider()),
          ],
        ),
        const SizedBox(height: 14),

        TextField(
          controller: _phoneCtrl,
          keyboardType: TextInputType.phone,
          textInputAction: TextInputAction.next,
          inputFormatters: const [UzPhoneInputFormatter()],
          decoration: const InputDecoration(
            labelText: 'Telefon raqami',
            hintText: '+998 90 123 45 67',
            prefixIcon: Icon(Icons.phone_outlined, size: 20),
            isDense: true,
          ),
          onChanged: (_) {
            if (_errorText != null) setState(() => _errorText = null);
          },
        ),
        const SizedBox(height: 12),

        TextField(
          controller: _passCtrl,
          obscureText: _obscurePass,
          textInputAction: TextInputAction.done,
          onSubmitted: (_) => _submitPasswordLogin(),
          decoration: InputDecoration(
            labelText: 'Parol',
            hintText: 'Parolingizni kiriting...',
            prefixIcon: const Icon(Icons.lock_outline_rounded, size: 20),
            isDense: true,
            suffixIcon: IconButton(
              onPressed: () => setState(() => _obscurePass = !_obscurePass),
              icon: Icon(
                _obscurePass
                    ? Icons.visibility_outlined
                    : Icons.visibility_off_outlined,
                size: 20,
              ),
            ),
          ),
          onChanged: (_) {
            if (_errorText != null) setState(() => _errorText = null);
          },
        ),

        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            onPressed: () => setState(() => _showServer = !_showServer),
            icon: Icon(
              _showServer ? Icons.expand_less : Icons.expand_more,
              size: 18,
            ),
            label: const Text(
              'Server manzili',
              style: TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
            ),
          ),
        ),
        if (_showServer)
          TextField(
            controller: _serverCtrl,
            keyboardType: TextInputType.url,
            autocorrect: false,
            decoration: const InputDecoration(
              labelText: 'Server manzili',
              prefixIcon: Icon(Icons.dns_outlined, size: 20),
              isDense: true,
            ),
          ),

        if (_errorText != null) ...[
          const SizedBox(height: 10),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            decoration: BoxDecoration(
              color: BariBizColors.danger.withValues(alpha: 0.12),
              borderRadius: BorderRadius.circular(10),
              border: Border.all(
                color: BariBizColors.danger.withValues(alpha: 0.4),
              ),
            ),
            child: Text(
              _errorText!,
              textAlign: TextAlign.center,
              style: const TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: BariBizColors.danger,
              ),
            ),
          ),
        ],

        const SizedBox(height: 16),
        FilledButton.icon(
          style: FilledButton.styleFrom(
            backgroundColor: BariBizColors.kassaEmerald,
            foregroundColor: Colors.white,
            minimumSize: const Size.fromHeight(48),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(14),
            ),
          ),
          onPressed: _busy ? null : _submitPasswordLogin,
          icon: const Icon(Icons.arrow_forward_rounded, size: 20),
          label: const Text(
            'DAVOM ETISH',
            style: TextStyle(fontSize: 14, fontWeight: FontWeight.w900),
          ),
        ),
      ],
    );
  }

  Widget _buildStagePin(BuildContext context, int stage, Color accent) {
    final c = widget.controller;
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final isCreate = stage == 1;
    final badgeText = isCreate
        ? (_pinConfirmStep
              ? '2-QADAM • PIN-KODNI TASDIQLANG'
              : '2-QADAM • XAVFSIZLIK PIN-KODI')
        : 'TEZKOR PIN-KOD ORQALI KIRISH';
    final titleText = isCreate
        ? (_pinConfirmStep
              ? 'PIN-kodni qayta kiriting'
              : '4 raqamli PIN-kod yarating')
        : 'Xush kelibsiz, ${c.auditorName}!';
    final subtitleText = isCreate
        ? "Keyingi kirishlarda parolsiz tez kirish uchun shaxsiy 4 raqamli PIN-kod o'rnating."
        : 'Ishni boshlash uchun 4 raqamli shaxsiy PIN-kodingizni tering.';

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Center(
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 5),
            decoration: BoxDecoration(
              color: accent.withValues(alpha: 0.14),
              borderRadius: BorderRadius.circular(12),
              border: Border.all(color: accent.withValues(alpha: 0.45)),
            ),
            child: Text(
              badgeText,
              style: TextStyle(
                fontSize: 10,
                fontWeight: FontWeight.w800,
                color: accent,
              ),
            ),
          ),
        ),
        const SizedBox(height: 12),
        Text(
          titleText,
          textAlign: TextAlign.center,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w900),
        ),
        const SizedBox(height: 5),
        Text(
          subtitleText,
          textAlign: TextAlign.center,
          style: TextStyle(fontSize: 12, color: muted, height: 1.35),
        ),
        const SizedBox(height: 20),

        // 4 Glowing PIN Dots
        Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: List.generate(4, (idx) {
            final filled = idx < _pinBuffer.length;
            return AnimatedContainer(
              duration: const Duration(milliseconds: 120),
              margin: const EdgeInsets.symmetric(horizontal: 8),
              width: 48,
              height: 48,
              decoration: BoxDecoration(
                color: filled
                    ? accent.withValues(alpha: 0.14)
                    : Theme.of(context).colorScheme.surfaceContainerLow,
                borderRadius: BorderRadius.circular(14),
                border: Border.all(
                  color: filled ? accent : Theme.of(context).dividerColor,
                  width: 2,
                ),
              ),
              child: filled
                  ? Center(
                      child: Container(
                        width: 14,
                        height: 14,
                        decoration: BoxDecoration(
                          color: accent,
                          shape: BoxShape.circle,
                        ),
                      ),
                    )
                  : null,
            );
          }),
        ),
        const SizedBox(height: 10),

        SizedBox(
          height: 22,
          child: Center(
            child: _errorText != null
                ? Text(
                    _errorText!,
                    textAlign: TextAlign.center,
                    style: const TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color: BariBizColors.danger,
                    ),
                  )
                : null,
          ),
        ),
        const SizedBox(height: 10),

        // Big Tactile Touchscreen PIN Numpad
        for (final row in const [
          ['1', '2', '3'],
          ['4', '5', '6'],
          ['7', '8', '9'],
        ]) ...[
          Row(
            children: [
              for (var i = 0; i < row.length; i++) ...[
                if (i > 0) const SizedBox(width: 10),
                Expanded(
                  child: _PinKeyButton(
                    label: row[i],
                    accent: accent,
                    onTap: () => _onPinDigit(row[i]),
                  ),
                ),
              ],
            ],
          ),
          const SizedBox(height: 10),
        ],
        Row(
          children: [
            Expanded(
              child: _PinKeyButton(
                label: 'C',
                accent: accent,
                isSecondary: true,
                onTap: _onPinClear,
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: _PinKeyButton(
                label: '0',
                accent: accent,
                onTap: () => _onPinDigit('0'),
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: _PinKeyButton(
                icon: Icons.backspace_outlined,
                accent: accent,
                isSecondary: true,
                onTap: _onPinBackspace,
              ),
            ),
          ],
        ),

        if (stage == 2) ...[
          const SizedBox(height: 14),
          TextButton(
            onPressed: _switchToLogin,
            child: Text(
              'Boshqa akkaunt / Parol orqali kirish',
              style: TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: muted,
              ),
            ),
          ),
        ],
      ],
    );
  }
}

class _PinKeyButton extends StatelessWidget {
  const _PinKeyButton({
    this.label,
    this.icon,
    required this.accent,
    required this.onTap,
    this.isSecondary = false,
  });

  final String? label;
  final IconData? icon;
  final Color accent;
  final VoidCallback onTap;
  final bool isSecondary;

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isSecondary
        ? (isDark ? const Color(0xFF1D1D24) : const Color(0xFFF1F5F9))
        : (isDark ? const Color(0xFF1A1A21) : const Color(0xFFF8FAFC));
    final fg = isSecondary
        ? Theme.of(context).colorScheme.onSurfaceVariant
        : Theme.of(context).colorScheme.onSurface;

    return Material(
      color: bg,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(14),
        side: BorderSide(color: Theme.of(context).dividerColor),
      ),
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        splashColor: accent.withValues(alpha: 0.25),
        onTap: onTap,
        child: SizedBox(
          height: 54,
          child: Center(
            child: icon != null
                ? Icon(icon, size: 21, color: fg)
                : Text(
                    label ?? '',
                    style: TextStyle(
                      fontSize: isSecondary ? 15 : 21,
                      fontWeight: FontWeight.w800,
                      color: fg,
                    ),
                  ),
          ),
        ),
      ),
    );
  }
}
