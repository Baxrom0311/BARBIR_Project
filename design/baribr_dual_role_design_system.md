---
name: "BARIBR Strict Two-Tone"
description: "Ultra-disciplined, high-contrast POS & Warehouse system with zero visual clutter: Kassa uses Emerald Green + Crisp White (Light) and Emerald Green + Jet Black (Dark); Ombor uses Vibrant Orange + White (Light) and Vibrant Orange + Jet Black (Dark)."
---

## Overview

BARIBR strictly limits palette noise by enforcing an uncompromising two-tone color philosophy across both application modes:
- **KASSA (Cashier Mode)**:
  - Light Mode: True Emerald Green (`#10B981`) primary + Crisp White (`#FFFFFF`) surfaces + `#F8FAFC` slate ground + `#0F172A` deep ink text.
  - Dark Mode: True Emerald Green (`#10B981`) primary + Deep Jet Black (`#0A0A0C`) / `#141417` surfaces + `#FFFFFF` crisp text.
- **OMBOR & ANALITIKA (Warehouse Mode)**:
  - Light Mode: Vibrant Orange (`#F97316`) primary + Crisp White (`#FFFFFF`) surfaces + `#FAFAFA` ground + `#18181B` deep charcoal text.
  - Dark Mode: Vibrant Orange (`#F97316`) primary + Deep Jet Black (`#09090B`) / `#141416` surfaces + `#FAFAFA` crisp white text.

No extraneous colors (no blues, roses, purples, cyans, or muddy tints). Badges, buttons, highlights, and borders strictly inherit either Emerald Green or Vibrant Orange alongside monochrome neutrals.

## Colors

```yaml
colors:
  primary: "#10B981"
  on-primary: "#393939"
  kassa-accent: "#10B981"
  kassa-accent-hover: "#059669"
  kassa-accent-soft: "#ECFDF5"
  kassa-accent-border: "#A7F3D0"
  ombor-accent: "#F97316"
  ombor-accent-hover: "#EA580C"
  ombor-accent-soft: "#271406"
  ombor-accent-border: "#7C2D12"
  kassa-light-bg: "#F8FAFC"
  kassa-light-surface: "#FFFFFF"
  kassa-light-border: "#E2E8F0"
  kassa-light-text: "#0F172A"
  kassa-light-muted: "#64748B"
  kassa-dark-bg: "#0A0A0C"
  kassa-dark-surface: "#141417"
  kassa-dark-border: "#26262B"
  kassa-dark-text: "#FFFFFF"
  kassa-dark-muted: "#A1A1AA"
  ombor-light-bg: "#FAFAFA"
  ombor-light-surface: "#FFFFFF"
  ombor-light-border: "#E4E4E7"
  ombor-light-text: "#18181B"
  ombor-light-muted: "#71717A"
  ombor-dark-bg: "#09090B"
  ombor-dark-surface: "#141416"
  ombor-dark-surface-elevated: "#1D1D21"
  ombor-dark-border: "#27272A"
  ombor-dark-text: "#FAFAFA"
  ombor-dark-muted: "#A1A1AA"
  success: "#10B981"
  warning: "#F97316"
  danger: "#EF4444"
```

## Typography

Typography strictly pairs Inter for UI labels and JetBrains Mono for prices, stock quantities, and pack ratios.

```yaml
typography:
  display-lg:
    fontFamily: "Inter"
    fontSize: 32px
    fontWeight: 700
    lineHeight: 40px
    letterSpacing: -0.5px
  display-lg-mobile:
    fontFamily: "Inter"
    fontSize: 26px
    fontWeight: 700
    lineHeight: 32px
    letterSpacing: -0.25px
  headline-lg:
    fontFamily: "Inter"
    fontSize: 22px
    fontWeight: 600
    lineHeight: 28px
  headline-md:
    fontFamily: "Inter"
    fontSize: 18px
    fontWeight: 600
    lineHeight: 24px
  headline-sm:
    fontFamily: "Inter"
    fontSize: 15px
    fontWeight: 600
    lineHeight: 20px
  body-lg:
    fontFamily: "Inter"
    fontSize: 15px
    fontWeight: 400
    lineHeight: 22px
  body-md:
    fontFamily: "Inter"
    fontSize: 13px
    fontWeight: 400
    lineHeight: 18px
  body-sm:
    fontFamily: "Inter"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 16px
  label-lg:
    fontFamily: "Inter"
    fontSize: 14px
    fontWeight: 600
    lineHeight: 20px
  label-md:
    fontFamily: "Inter"
    fontSize: 12px
    fontWeight: 600
    lineHeight: 16px
  label-sm:
    fontFamily: "Inter"
    fontSize: 11px
    fontWeight: 500
    lineHeight: 14px
  mono-num:
    fontFamily: "JetBrains Mono"
    fontSize: 14px
    fontWeight: 500
    lineHeight: 18px
  mono-lg:
    fontFamily: "JetBrains Mono"
    fontSize: 20px
    fontWeight: 700
    lineHeight: 26px
```

## Layout & Spacing

Engineered for 1366x768 touchscreen monoblock desktop terminals:
- 52px top app bar
- Clean 1px hairlines without decorative gradients or superfluous colored tags
- High tactile tap targets (min 48px, steppers 40px+, payment triggers 60px+)

```yaml
spacing:
  gutter-xs: 4px
  gutter-sm: 8px
  gutter-md: 12px
  gutter-lg: 16px
  gutter-xl: 20px
  section: 24px
```

## Elevation & Depth

Crisp flat native geometry (Slint GUI style) with clean 1px borders, eliminating heavy multi-color glow effects and retaining pure functional clarity.

## Shapes

```yaml
rounded:
  sm: 4px
  DEFAULT: 6px
  md: 8px
  lg: 12px
  xl: 16px
  full: 9999px
```

## Motion & Micro-interaction

```yaml
motion:
  state-change:
    duration: 80ms
    delay: 0ms
    timingFunction: ease-out
```

## Voice & Content Strategy

Pure Uzbek (Latin script) retail terminology: "Kassa", "Ombor", "Sotuv", "Qoldiq", "JAMI", "To'lov", "Kirim", "Foyda".
