import 'dart:async';
import 'package:flutter/material.dart';
import '../../core/state/app_controller.dart';
import '../../core/state/waiter_controller.dart';
import '../../core/theme/app_theme.dart';
import '../../core/utils/today_summary.dart';
import '../analytics/analytics_screen.dart';
import '../settings/settings_screen.dart';
import '../shifts/shifts_screen.dart';
import '../today/today_screen.dart';
import '../waiter/waiter_screen.dart';
import '../warehouse/warehouse_screen.dart';

/// Android Ombor & Kirim Companion Shell:
/// - First Tab: `Bugun` (today's sales, profit, open shifts, alert chips)
/// - Tab: `Ombor` (Live POS catalog, + Yangi tovar, + Kirim, Harakatlar)
/// - Center Pill: `Skaner` (menu: delivery session, single scan, invoice photo)
/// - Last Tab: `POS Ulash` (1-tap QR Pairing, Wi-Fi Auto-Find, Sync status, Profile)
class AppShell extends StatefulWidget {
  const AppShell({super.key, required this.controller});

  final AppController controller;

  @override
  State<AppShell> createState() => _AppShellState();
}

class _AppShellState extends State<AppShell> with WidgetsBindingObserver {
  int _tab = 0; // 0 = Bugun, 1 = Ombor, 2 = Smenalar, 3 = Tahlil, 4 = POS Ulash, 5 = Ofitsiant

  /// Created only for a cafe with the waiter app + tables on (a shop never gets one).
  WaiterController? _waiter;
  final GlobalKey<TodayScreenState> _todayKey = GlobalKey<TodayScreenState>();
  final GlobalKey<WarehouseScreenState> _warehouseKey =
      GlobalKey<WarehouseScreenState>();
  final GlobalKey<AnalyticsScreenState> _analyticsKey =
      GlobalKey<AnalyticsScreenState>();
  final GlobalKey<ShiftsScreenState> _shiftsKey = GlobalKey<ShiftsScreenState>();

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _waiter?.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(widget.controller.syncAll(silent: true));
      unawaited(_todayKey.currentState?.refresh());
    }
  }

  Future<void> _onQuickScanTap() async {
    if (_tab != 1) {
      setState(() => _tab = 1);
      await Future<void>.delayed(const Duration(milliseconds: 50));
    }
    await _warehouseKey.currentState?.openScanMenu();
  }

  /// A "Bugun" chip was tapped: open the list that fixes it.
  void _onTodayJump(TodayAlertKind kind) {
    switch (kind) {
      case TodayAlertKind.low:
        _openOmbor('low');
      case TodayAlertKind.out:
        _openOmbor('out');
      case TodayAlertKind.expiring:
        _openOmbor('expiring');
      case TodayAlertKind.pendingHandover:
        _openShifts('pending');
      case TodayAlertKind.forgottenShift:
        _openShifts('forgotten');
      case TodayAlertKind.rejectedSync:
        setState(() => _tab = 4);
    }
  }

  void _openOmbor(String filter) {
    setState(() => _tab = 1);
    _warehouseKey.currentState?.applyStockFilter(filter);
  }

  void _openShifts(String? status) {
    setState(() => _tab = 2);
    _shiftsKey.currentState?.jumpToFilter(status);
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    return AnimatedBuilder(
      animation: c,
      builder: (context, _) {
        final showWaiter = c.shopFeatures.showsWaiter;
        WaiterController? waiter = _waiter;
        if (showWaiter && waiter == null) {
          waiter = _waiter = c.createWaiterController();
          unawaited(waiter.load());
        }
        // The waiter tab disappeared (features changed): fall back to the first tab.
        final tab = (_tab == 5 && !showWaiter) ? 0 : _tab;
        final screens = [
          TodayScreen(
            key: _todayKey,
            controller: c,
            onJump: _onTodayJump,
          ),
          WarehouseScreen(
            key: _warehouseKey,
            controller: c,
            onOpenSettings: () => setState(() => _tab = 4),
          ),
          ShiftsScreen(key: _shiftsKey, source: c.shiftsSource),
          AnalyticsScreen(key: _analyticsKey, controller: c),
          SettingsScreen(
            controller: c,
            embedded: true,
          ),
          if (showWaiter && waiter != null)
            WaiterScreen(
              controller: c,
              waiter: waiter,
              active: tab == 5,
              onOpenSettings: () => setState(() => _tab = 4),
            )
          else
            const SizedBox.shrink(),
        ];

        final isDark = Theme.of(context).brightness == Brightness.dark;
        final barBg = isDark ? const Color(0xFF0E0E12) : Colors.white;
        final borderCol =
            isDark ? BariBizColors.darkBorder : BariBizColors.lightBorder;

        return Scaffold(
          body: IndexedStack(index: tab, children: screens),
          bottomNavigationBar: Container(
            decoration: BoxDecoration(
              color: barBg,
              border: Border(top: BorderSide(color: borderCol, width: 1)),
            ),
            child: SafeArea(
              top: false,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 7),
                child: Row(
                  children: [
                    _NavTabItem(
                      icon: Icons.today_outlined,
                      activeIcon: Icons.today_rounded,
                      label: 'Bugun',
                      selected: tab == 0,
                      accent: BariBizColors.kassaEmerald,
                      onTap: () {
                        setState(() => _tab = 0);
                        unawaited(_todayKey.currentState?.refresh());
                      },
                    ),
                    const SizedBox(width: 4),
                    _NavTabItem(
                      icon: Icons.inventory_2_outlined,
                      activeIcon: Icons.inventory_2_rounded,
                      label: 'Ombor',
                      selected: tab == 1,
                      accent: BariBizColors.omborOrange,
                      badgeCount: c.outbox.length,
                      onTap: () => setState(() => _tab = 1),
                    ),
                    const SizedBox(width: 4),
                    // Center camera scanner button: opens the scan menu (Kirim sessiyasi, bitta skaner, AI chek)
                    Expanded(
                      child: Material(
                        color: BariBizColors.omborOrange,
                        borderRadius: BorderRadius.circular(16),
                        elevation: 2,
                        shadowColor:
                            BariBizColors.omborOrange.withValues(alpha: 0.35),
                        child: InkWell(
                          key: const Key('shell-scan-pill'),
                          borderRadius: BorderRadius.circular(16),
                          onTap: _onQuickScanTap,
                          child: const Padding(
                            padding: EdgeInsets.symmetric(
                              horizontal: 2,
                              vertical: 6,
                            ),
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Icon(
                                  Icons.qr_code_scanner_rounded,
                                  color: Colors.white,
                                  size: 22,
                                ),
                                SizedBox(height: 2),
                                Text(
                                  'SKANER',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    color: Colors.white,
                                    fontSize: 10,
                                    fontWeight: FontWeight.w900,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 4),
                    _NavTabItem(
                      icon: Icons.receipt_long_outlined,
                      activeIcon: Icons.receipt_long_rounded,
                      label: 'Smenalar',
                      selected: tab == 2,
                      accent: BariBizColors.omborOrange,
                      onTap: () {
                        setState(() => _tab = 2);
                        _shiftsKey.currentState?.ensureLoaded();
                      },
                    ),
                    const SizedBox(width: 4),
                    _NavTabItem(
                      icon: Icons.insights_outlined,
                      activeIcon: Icons.insights_rounded,
                      label: 'Tahlil',
                      selected: tab == 3,
                      accent: BariBizColors.info,
                      onTap: () {
                        setState(() => _tab = 3);
                        _analyticsKey.currentState?.ensureLoaded();
                      },
                    ),
                    const SizedBox(width: 4),
                    if (showWaiter) ...[
                      _NavTabItem(
                        key: const Key('shell-waiter-tab'),
                        icon: Icons.room_service_outlined,
                        activeIcon: Icons.room_service_rounded,
                        label: 'Ofitsiant',
                        selected: tab == 5,
                        accent: BariBizColors.omborOrange,
                        onTap: () => setState(() => _tab = 5),
                      ),
                      const SizedBox(width: 4),
                    ],
                    _NavTabItem(
                      icon: Icons.wifi_tethering_outlined,
                      activeIcon: Icons.wifi_tethering_rounded,
                      label: 'POS Ulash',
                      selected: tab == 4,
                      accent: BariBizColors.kassaEmerald,
                      // Red = the server rejected queued events (they never arrive on their own).
                      statusDotColor: c.failedEvents.isNotEmpty
                          ? BariBizColors.danger
                          : (c.isOnline
                                ? BariBizColors.kassaEmerald
                                : BariBizColors.omborOrange),
                      onTap: () => setState(() => _tab = 4),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

class _NavTabItem extends StatelessWidget {
  const _NavTabItem({
    super.key,
    required this.icon,
    required this.activeIcon,
    required this.label,
    required this.selected,
    required this.accent,
    required this.onTap,
    this.badgeCount = 0,
    this.statusDotColor,
  });

  final IconData icon;
  final IconData activeIcon;
  final String label;
  final bool selected;
  final Color accent;
  final VoidCallback onTap;
  final int badgeCount;
  final Color? statusDotColor;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final fg = selected ? accent : muted;
    return Expanded(
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        onTap: onTap,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 160),
          padding: const EdgeInsets.symmetric(vertical: 6),
          decoration: BoxDecoration(
            color: selected ? accent.withValues(alpha: 0.12) : Colors.transparent,
            borderRadius: BorderRadius.circular(14),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Stack(
                clipBehavior: Clip.none,
                children: [
                  Icon(selected ? activeIcon : icon, size: 22, color: fg),
                  if (badgeCount > 0)
                    Positioned(
                      right: -10,
                      top: -5,
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 5,
                          vertical: 1,
                        ),
                        decoration: BoxDecoration(
                          color: accent,
                          borderRadius: BorderRadius.circular(10),
                        ),
                        child: Text(
                          '$badgeCount',
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 9.5,
                            fontWeight: FontWeight.w800,
                          ),
                        ),
                      ),
                    ),
                  if (statusDotColor != null)
                    Positioned(
                      right: -4,
                      top: -2,
                      child: Container(
                        width: 8,
                        height: 8,
                        decoration: BoxDecoration(
                          color: statusDotColor,
                          shape: BoxShape.circle,
                        ),
                      ),
                    ),
                ],
              ),
              const SizedBox(height: 3),
              Text(
                label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 10.5,
                  fontWeight: selected ? FontWeight.w800 : FontWeight.w600,
                  color: fg,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
