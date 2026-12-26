import 'package:flutter/material.dart';

/// BARIBR / Bari Biz! Strict Two-Tone Design System
/// Zero muddy Material 3 tonal tints — pure white/slate/obsidian neutrals +
/// crisp Emerald Green (#10B981) for Kassa and Vibrant Orange (#F97316) for Ombor.
class BariBizColors {
  static const kassaEmerald = Color(0xFF10B981);
  static const kassaEmeraldDark = Color(0xFF059669);
  static const kassaEmeraldSoft = Color(0xFFECFDF5);

  static const omborOrange = Color(0xFFF97316);
  static const omborOrangeDark = Color(0xFFEA580C);
  static const omborOrangeSoft = Color(0xFFFFF7ED);

  static const obsidian = Color(0xFF111318);
  static const obsidianElevated = Color(0xFF1C2029);
  static const obsidianBorder = Color(0xFF282D38);

  static const danger = Color(0xFFEF4444);
  static const dangerSoft = Color(0xFFFEF2F2);
  static const warning = Color(0xFFF59E0B);
  static const info = Color(0xFF3B82F6);

  // Crisp Light Surfaces (pure neutral cool slate — ZERO peach/brown!)
  static const lightCanvas = Color(0xFFF4F6F9);
  static const lightCard = Color(0xFFFFFFFF);
  static const lightSubtle = Color(0xFFF8FAFC);
  static const lightBorder = Color(0xFFE2E8F0);
  static const lightTextPrimary = Color(0xFF0F172A);
  static const lightTextMuted = Color(0xFF64748B);

  // Deep Dark Surfaces (pure jet black + charcoal — ZERO brown!)
  static const darkCanvas = Color(0xFF09090B);
  static const darkCard = Color(0xFF141417);
  static const darkSurfaceSubtle = Color(0xFF1D1D22);
  static const darkBorder = Color(0xFF27272A);
  static const darkTextPrimary = Color(0xFFFAFAFA);
  static const darkTextMuted = Color(0xFFA1A1AA);
}

class BariBizTheme {
  static ThemeData light() {
    const scheme = ColorScheme(
      brightness: Brightness.light,
      primary: BariBizColors.omborOrange,
      onPrimary: Colors.white,
      secondary: BariBizColors.kassaEmerald,
      onSecondary: Colors.white,
      error: BariBizColors.danger,
      onError: Colors.white,
      surface: BariBizColors.lightCard,
      onSurface: BariBizColors.lightTextPrimary,
      onSurfaceVariant: BariBizColors.lightTextMuted,
      surfaceContainerLowest: Colors.white,
      surfaceContainerLow: BariBizColors.lightSubtle,
      surfaceContainer: Color(0xFFF1F5F9),
      surfaceContainerHigh: Color(0xFFE2E8F0),
      surfaceContainerHighest: Color(0xFFE2E8F0),
      outline: BariBizColors.lightBorder,
      outlineVariant: BariBizColors.lightBorder,
      surfaceTint: Colors.transparent,
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.light,
      colorScheme: scheme,
      scaffoldBackgroundColor: BariBizColors.lightCanvas,
      dividerColor: BariBizColors.lightBorder,
      splashFactory: InkRipple.splashFactory,
      appBarTheme: const AppBarTheme(
        backgroundColor: BariBizColors.lightCard,
        foregroundColor: BariBizColors.lightTextPrimary,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        scrolledUnderElevation: 0.5,
        centerTitle: false,
      ),
      cardTheme: CardThemeData(
        color: BariBizColors.lightCard,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(16),
          side: const BorderSide(color: BariBizColors.lightBorder, width: 1),
        ),
      ),
      chipTheme: ChipThemeData(
        backgroundColor: BariBizColors.lightCard,
        selectedColor: BariBizColors.obsidian,
        surfaceTintColor: Colors.transparent,
        side: const BorderSide(color: BariBizColors.lightBorder),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: BariBizColors.lightCard,
        hintStyle: const TextStyle(
          color: BariBizColors.lightTextMuted,
          fontSize: 13.5,
          fontWeight: FontWeight.w500,
        ),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(14),
          borderSide: const BorderSide(color: BariBizColors.lightBorder),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(14),
          borderSide: const BorderSide(color: BariBizColors.lightBorder),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(14),
          borderSide: const BorderSide(
            color: BariBizColors.omborOrange,
            width: 1.5,
          ),
        ),
        contentPadding: const EdgeInsets.symmetric(
          horizontal: 14,
          vertical: 12,
        ),
      ),
      bottomSheetTheme: const BottomSheetThemeData(
        backgroundColor: BariBizColors.lightCard,
        surfaceTintColor: Colors.transparent,
      ),
      dialogTheme: const DialogThemeData(
        backgroundColor: BariBizColors.lightCard,
        surfaceTintColor: Colors.transparent,
      ),
    );
  }

  static ThemeData dark() {
    const scheme = ColorScheme(
      brightness: Brightness.dark,
      primary: BariBizColors.omborOrange,
      onPrimary: Colors.white,
      secondary: BariBizColors.kassaEmerald,
      onSecondary: Colors.white,
      error: BariBizColors.danger,
      onError: Colors.white,
      surface: BariBizColors.darkCard,
      onSurface: BariBizColors.darkTextPrimary,
      onSurfaceVariant: BariBizColors.darkTextMuted,
      surfaceContainerLowest: BariBizColors.darkCanvas,
      surfaceContainerLow: BariBizColors.darkCard,
      surfaceContainer: BariBizColors.darkSurfaceSubtle,
      surfaceContainerHigh: Color(0xFF27272E),
      surfaceContainerHighest: Color(0xFF27272E),
      outline: BariBizColors.darkBorder,
      outlineVariant: BariBizColors.darkBorder,
      surfaceTint: Colors.transparent,
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.dark,
      colorScheme: scheme,
      scaffoldBackgroundColor: BariBizColors.darkCanvas,
      dividerColor: BariBizColors.darkBorder,
      appBarTheme: const AppBarTheme(
        backgroundColor: BariBizColors.darkCard,
        foregroundColor: BariBizColors.darkTextPrimary,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        scrolledUnderElevation: 0.5,
        centerTitle: false,
      ),
      cardTheme: CardThemeData(
        color: BariBizColors.darkCard,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(16),
          side: const BorderSide(color: BariBizColors.darkBorder, width: 1),
        ),
      ),
      chipTheme: ChipThemeData(
        backgroundColor: BariBizColors.darkCard,
        selectedColor: BariBizColors.omborOrange,
        surfaceTintColor: Colors.transparent,
        side: const BorderSide(color: BariBizColors.darkBorder),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: BariBizColors.darkSurfaceSubtle,
        hintStyle: const TextStyle(
          color: BariBizColors.darkTextMuted,
          fontSize: 13.5,
        ),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(14),
          borderSide: const BorderSide(color: BariBizColors.darkBorder),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(14),
          borderSide: const BorderSide(color: BariBizColors.darkBorder),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(14),
          borderSide: const BorderSide(
            color: BariBizColors.omborOrange,
            width: 1.5,
          ),
        ),
        contentPadding: const EdgeInsets.symmetric(
          horizontal: 14,
          vertical: 12,
        ),
      ),
      bottomSheetTheme: const BottomSheetThemeData(
        backgroundColor: BariBizColors.darkCard,
        surfaceTintColor: Colors.transparent,
      ),
      dialogTheme: const DialogThemeData(
        backgroundColor: BariBizColors.darkCard,
        surfaceTintColor: Colors.transparent,
      ),
    );
  }
}
