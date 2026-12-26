import 'package:flutter/material.dart';
import 'core/app_navigator.dart';
import 'core/state/app_controller.dart';
import 'core/theme/app_theme.dart';
import 'features/auth/login_screen.dart';
import 'features/shell/app_shell.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final controller = AppController();
  await controller.init(enableAutoSync: true);
  runApp(BariBizMobileApp(controller: controller));
}

class BariBizMobileApp extends StatelessWidget {
  const BariBizMobileApp({super.key, required this.controller});

  final AppController controller;

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: controller,
      builder: (context, _) {
        return MaterialApp(
          title: 'Bari Biz! Mobile',
          navigatorKey: appNavigatorKey,
          debugShowCheckedModeBanner: false,
          theme: BariBizTheme.light(),
          darkTheme: BariBizTheme.dark(),
          themeMode: controller.darkMode ? ThemeMode.dark : ThemeMode.light,
          home: controller.isAuthenticated
              ? AppShell(controller: controller)
              : MobileLoginScreen(controller: controller),
        );
      },
    );
  }
}
