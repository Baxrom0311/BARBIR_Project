//! Fit-to-window UI scaling. The layouts are designed for a 1024x768 logical canvas; the scale factor is
//! derived from the physical window size so that canvas is always available (small windows shrink the UI,
//! big monitors enlarge it instead of leaving everything tiny). Wider/taller aspect ratios simply give the
//! stretching layouts more room.
use crate::*;
use slint::platform::WindowEvent;
use std::sync::atomic::{AtomicU32, Ordering};

const BASE_W: f32 = 1024.0;
const BASE_H: f32 = 768.0;
const MIN_SCALE: f32 = 0.4;
const MAX_SCALE: f32 = 4.0;

static LAST_SCALE_BITS: AtomicU32 = AtomicU32::new(0);

/// Scale factor that makes the logical window size >= 1024x768 for the given physical size.
pub(crate) fn fit_scale(physical_w: u32, physical_h: u32) -> f32 {
    if physical_w == 0 || physical_h == 0 {
        return 1.0;
    }
    (physical_w as f32 / BASE_W)
        .min(physical_h as f32 / BASE_H)
        .clamp(MIN_SCALE, MAX_SCALE)
}

/// Called from the UI status timer; only touches the window when the target scale really changed.
pub(crate) fn apply(ui: &MainWindow) {
    let size = ui.window().size();
    let target = fit_scale(size.width, size.height);
    // Compare with the scale the window REALLY has (the OS may reset it on DPI / monitor changes).
    let current = ui.window().scale_factor();
    if (target - current).abs() > 0.01 {
        LAST_SCALE_BITS.store(target.to_bits(), Ordering::Relaxed);
        ui.window().dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: target,
        });
        // The layout root follows the LOGICAL window size, which must be recomputed for the new scale.
        ui.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(
                size.width as f32 / target,
                size.height as f32 / target,
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::fit_scale;

    #[test]
    fn test_fit_scale_keeps_base_canvas_available() {
        assert!((fit_scale(1024, 768) - 1.0).abs() < 1e-6);
        // Retina Mac: physical 2x -> scale 2, logical stays 1024x768
        assert!((fit_scale(2048, 1536) - 2.0).abs() < 1e-6);
        // Full HD monitor: height is the limit -> 1.406, logical 1365x768
        assert!((fit_scale(1920, 1080) - 1.40625).abs() < 1e-4);
        // Small window shrinks the UI instead of clipping it
        assert!((fit_scale(800, 600) - 0.78125).abs() < 1e-4);
        // Degenerate sizes never panic
        assert_eq!(fit_scale(0, 0), 1.0);
    }
}
