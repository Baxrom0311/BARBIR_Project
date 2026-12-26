use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
use std::sync::atomic::AtomicU64;

// The Windows touch keyboard (TabTip / TextInputHost / osk) must NEVER appear: the till only uses its own
// in-app keyboard (ui/components/touch_keyboard.slint). This module therefore only ever turns the
// Windows one OFF (registry auto-invoke = 0 + a small guard thread that hides it if it shows up anyway).
static GUARD_STARTED: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static LAST_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "windows")]
static GUARD_THREAD: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();

/// Injects Unicode text directly into whichever Slint TextInput currently has focus
/// at 0ms latency using Win32 `SendInput` (`KEYEVENTF_UNICODE`). Works identically on
/// Windows 8/8.1/10/11/LTSC/Monoblocks/AnyDesk without ever spawning TabTip/osk.exe!
pub fn send_unicode_text(text: &str) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            KEYEVENTF_UNICODE, VIRTUAL_KEY,
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        if utf16.is_empty() {
            return;
        }
        let mut inputs: Vec<INPUT> = Vec::with_capacity(utf16.len() * 2);
        for unit in utf16 {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = text;
    }
}

/// Sends a Backspace keystroke to the currently focused input.
pub fn send_backspace() {
    #[cfg(target_os = "windows")]
    send_vk(0x08); // VK_BACK
}

/// Sends an Enter / Return keystroke to the currently focused input.
pub fn send_enter() {
    #[cfg(target_os = "windows")]
    send_vk(0x0D); // VK_RETURN
}

/// Clears the currently focused input cleanly via `Ctrl+A` followed by `Backspace`.
pub fn send_select_all_and_delete() {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
            KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_A, VK_BACK, VK_CONTROL,
        };
        let mk = |vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [
            mk(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
            mk(VK_A, KEYBD_EVENT_FLAGS(0)),
            mk(VK_A, KEYEVENTF_KEYUP),
            mk(VK_CONTROL, KEYEVENTF_KEYUP),
            mk(VK_BACK, KEYBD_EVENT_FLAGS(0)),
            mk(VK_BACK, KEYEVENTF_KEYUP),
        ];
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

#[cfg(target_os = "windows")]
fn send_vk(vk_code: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY,
    };
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk_code),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk_code),
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Officially disables Windows 8/8.1/10/11 screen edge touch swipe gestures
/// (left-edge Task View / Widgets, right-edge Action Center, top-edge snap)
/// for all top-level windows of this app using Microsoft's documented
/// `SHGetPropertyStoreForWindow` + `PKEY_EdgeGesture_DisableTouchWhenFullscreen`.
/// Requires zero Admin privileges.
pub fn disable_edge_gestures_for_current_app() -> bool {
    #[cfg(target_os = "windows")]
    {
        disable_edge_gestures_windows()
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Strictly strips all Windows system titlebar/caption/border styles (`WS_CAPTION`, `WS_THICKFRAME`,
/// `WS_DLGFRAME`, `WS_BORDER`, `WS_SYSMENU`) from our top-level HWND and fits it cleanly to the
/// active monitor work area so the native Windows system titlebar NEVER appears at the top,
/// while keeping `HWND_NOTOPMOST` so Windows Touch Keyboard still renders cleanly on top.
pub fn enforce_frameless_window_for_current_app(cover_taskbar: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        enforce_frameless_windows(cover_taskbar)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = cover_taskbar;
        false
    }
}

#[cfg(target_os = "windows")]
fn enforce_frameless_windows(cover_taskbar: bool) -> bool {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND_NOTOPMOST,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_CLIENTEDGE,
        WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE, WS_EX_WINDOWEDGE, WS_MAXIMIZE, WS_MAXIMIZEBOX,
        WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    };

    let hwnds = list_current_process_visible_hwnds();
    if hwnds.is_empty() {
        return false;
    }

    let strip_style = (WS_CAPTION.0
        | WS_THICKFRAME.0
        | WS_DLGFRAME.0
        | WS_BORDER.0
        | WS_SYSMENU.0
        | WS_MINIMIZEBOX.0
        | WS_MAXIMIZEBOX.0
        | WS_MAXIMIZE.0) as i32;
    let strip_ex = (WS_EX_DLGMODALFRAME.0
        | WS_EX_CLIENTEDGE.0
        | WS_EX_STATICEDGE.0
        | WS_EX_WINDOWEDGE.0) as i32;

    let mut applied = false;
    for hwnd in hwnds {
        unsafe {
            let cur_style = GetWindowLongW(hwnd, GWL_STYLE);
            let new_style = (cur_style & !strip_style) | (WS_POPUP.0 as i32);
            if new_style != cur_style {
                SetWindowLongW(hwnd, GWL_STYLE, new_style);
            }
            let cur_ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let new_ex = cur_ex & !strip_ex;
            if new_ex != cur_ex {
                SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex);
            }

            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                // CRITICAL Windows DWM Rule:
                // A WS_POPUP window matching the exact full `rcMonitor` rect triggers
                // Windows' Exclusive Fullscreen Z-order hijack, which pushes Windows Touch
                // Keyboard (`TabTip.exe` / `TextInputHost.exe` / `osk.exe`) BEHIND our app!
                // Using `rcWork` (default) or `rcMonitor.bottom - 1` (F11 mode) strips the
                // Windows titlebar 100% while GUARANTEEING the Windows keyboard always stays ON TOP!
                let (left, top, width, height) = if cover_taskbar {
                    let rc = mi.rcMonitor;
                    (
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        (rc.bottom - rc.top - 1).max(400),
                    )
                } else {
                    let rc = mi.rcWork;
                    (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
                };
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    left,
                    top,
                    width,
                    height,
                    SWP_FRAMECHANGED | SWP_NOACTIVATE,
                );
                applied = true;
            }
        }
    }
    applied
}

#[cfg(target_os = "windows")]
fn list_current_process_visible_hwnds() -> Vec<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };

    struct EnumCtx {
        pid: u32,
        hwnds: Vec<HWND>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
        if win_pid == ctx.pid && IsWindowVisible(hwnd).as_bool() {
            // Skip Windows IME / tooltip / overlay helper windows (e.g., UZB language badge)
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0 {
                return BOOL(1);
            }
            if GetWindow(hwnd, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false) {
                return BOOL(1);
            }
            let mut title_buf = [0u16; 128];
            let title_len = GetWindowTextW(hwnd, &mut title_buf);
            let title = String::from_utf16_lossy(&title_buf[..title_len as usize]);
            let mut rect = RECT::default();
            let big_enough = GetWindowRect(hwnd, &mut rect).is_ok()
                && (rect.right - rect.left) >= 600
                && (rect.bottom - rect.top) >= 400;
            if title.contains("Bari Biz") || big_enough {
                ctx.hwnds.push(hwnd);
            }
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        pid: std::process::id(),
        hwnds: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }
    ctx.hwnds
}

#[cfg(target_os = "windows")]
fn disable_edge_gestures_windows() -> bool {
    use std::ffi::c_void;
    use windows::core::{GUID, HRESULT};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    const IID_IPROPERTY_STORE: GUID = GUID::from_u128(0x886D8EEB_8CF2_4446_8D02_CDBA1DBDCF99);
    // PKEY_EdgeGesture_DisableTouchWhenFullscreen = {32CE38B2-2C9A-41B1-9BC5-B3784394AA44}, pid 2
    const FMTID_EDGE_GESTURE: GUID = GUID::from_u128(0x32CE38B2_2C9A_41B1_9BC5_B3784394AA44);
    const VT_BOOL: u16 = 11;
    const VARIANT_TRUE: i16 = -1;

    #[repr(C)]
    struct PropertyKey {
        fmtid: GUID,
        pid: u32,
    }

    #[repr(C, align(8))]
    struct RawPropVariantBool {
        vt: u16,
        reserved1: u16,
        reserved2: u16,
        reserved3: u16,
        bool_val: i16,
        _pad: [u8; 14],
    }

    #[repr(C)]
    struct IPropertyStoreVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
        get_at: unsafe extern "system" fn(*mut c_void, u32, *mut PropertyKey) -> HRESULT,
        get_value:
            unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut c_void) -> HRESULT,
        set_value: unsafe extern "system" fn(
            *mut c_void,
            *const PropertyKey,
            *const RawPropVariantBool,
        ) -> HRESULT,
        commit: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    }

    #[repr(C)]
    struct IPropertyStoreRaw {
        vtbl: *const IPropertyStoreVtbl,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetPropertyStoreForWindow(
            hwnd: HWND,
            riid: *const GUID,
            ppv: *mut *mut c_void,
        ) -> HRESULT;
    }

    let hwnds = list_current_process_visible_hwnds();
    if hwnds.is_empty() {
        return false;
    }

    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    let key = PropertyKey {
        fmtid: FMTID_EDGE_GESTURE,
        pid: 2,
    };
    let val = RawPropVariantBool {
        vt: VT_BOOL,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        bool_val: VARIANT_TRUE,
        _pad: [0u8; 14],
    };

    let mut applied = false;
    for hwnd in hwnds {
        unsafe {
            let mut store_ptr: *mut c_void = std::ptr::null_mut();
            let hr = SHGetPropertyStoreForWindow(hwnd, &IID_IPROPERTY_STORE, &mut store_ptr);
            if hr.is_ok() && !store_ptr.is_null() {
                let store = store_ptr as *mut IPropertyStoreRaw;
                let vtbl = (*store).vtbl;
                if ((*vtbl).set_value)(store_ptr, &key, &val).is_ok() {
                    let _ = ((*vtbl).commit)(store_ptr);
                    applied = true;
                }
                let _ = ((*vtbl).release)(store_ptr);
            }
        }
    }

    if com_ok {
        unsafe { CoUninitialize() };
    }
    applied
}

/// HKCU values (under `Software\Microsoft\TabletTip\1.7`) that make Windows pop the touch keyboard by itself
/// when a text field gets focus. All are forced to 0 (never auto-invoke). HKCU only, no admin rights needed.
#[allow(dead_code)]
pub const TABLETTIP_AUTO_INVOKE_OFF: [(&str, u32); 2] = [
    ("EnableDesktopModeAutoInvoke", 0),
    ("TouchKeyboardTapInvoke", 0),
];

/// `true` when `class` / `title` identify one of the Windows keyboards we hide
/// (TabTip, the Win10/11 TextInputHost CoreWindow, the classic osk.exe).
#[allow(dead_code)]
pub fn is_windows_keyboard_window(class: &str, title: &str) -> bool {
    match class {
        "IPTip_Main_Window" | "OSKMainClass" => true,
        "Windows.UI.Core.CoreWindow" => title == "Microsoft Text Input Application",
        _ => false,
    }
}

/// Rate limit helper: at least `gap_ms` since `last_ms` (a clock that went backwards counts as not elapsed).
#[allow(dead_code)]
pub fn gap_elapsed(last_ms: u64, now_ms: u64, gap_ms: u64) -> bool {
    now_ms.saturating_sub(last_ms) >= gap_ms
}

/// Tells Windows (current user only) never to open the touch keyboard on a focused text field.
/// Idempotent. Returns `true` when at least one value was written (always `false` off Windows).
#[allow(dead_code)]
pub fn disable_windows_keyboard_auto_invoke() -> bool {
    #[cfg(target_os = "windows")]
    {
        set_tablettip_auto_invoke_off()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Starts (once) the background guard: registry auto-invoke off, then every ~120 ms hide
/// TabTip / TextInputHost / osk if one of them appeared. Never steals focus, never panics.
pub fn spawn_keyboard_guard() {
    if GUARD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = set_tablettip_auto_invoke_off();
        let spawned = std::thread::Builder::new()
            .name("kbd-guard".into())
            .spawn(guard_loop);
        if spawned.is_err() {
            GUARD_STARTED.store(false, Ordering::SeqCst);
        }
    }
}

/// Wakes the guard immediately (call on in-app keyboard use / focus changes) instead of waiting for its timer.
pub fn kick_keyboard_guard() {
    #[cfg(target_os = "windows")]
    {
        if let Some(t) = GUARD_THREAD.get() {
            t.unpark();
        }
    }
}

#[cfg(target_os = "windows")]
fn set_tablettip_auto_invoke_off() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_DWORD,
    };
    let mut wrote = false;
    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\TabletTip\\1.7"),
            &mut hkey,
        )
        .is_ok()
        {
            let zero = 0u32.to_le_bytes();
            if RegSetValueExW(
                hkey,
                w!("EnableDesktopModeAutoInvoke"),
                0,
                REG_DWORD,
                Some(&zero),
            )
            .is_ok()
            {
                wrote = true;
            }
            if RegSetValueExW(
                hkey,
                w!("TouchKeyboardTapInvoke"),
                0,
                REG_DWORD,
                Some(&zero),
            )
            .is_ok()
            {
                wrote = true;
            }
            let _ = RegCloseKey(hkey);
        }
    }
    wrote
}

#[cfg(target_os = "windows")]
fn guard_loop() {
    use std::time::Duration;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    let _ = GUARD_THREAD.set(std::thread::current());
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let mut ticks: u32 = 0;
    loop {
        let _ = hide_visible_windows_keyboard();
        ticks = ticks.wrapping_add(1);
        // Re-assert the registry values about every 12 s (something else may have flipped them back).
        if ticks % 100 == 0 {
            let _ = set_tablettip_auto_invoke_off();
        }
        std::thread::park_timeout(Duration::from_millis(120));
    }
}

#[cfg(target_os = "windows")]
fn is_hwnd_cloaked(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use std::ffi::c_void;
    use windows::core::HRESULT;
    use windows::Win32::Foundation::HWND;

    const DWMWA_CLOAKED: u32 = 14;
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *mut c_void,
            cbattribute: u32,
        ) -> HRESULT;
    }
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr.is_ok() && cloaked != 0
}

/// A keyboard window that is really on screen (visible, not DWM-cloaked, non-trivial size).
#[cfg(target_os = "windows")]
fn keyboard_hwnd_shown(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};
    unsafe {
        if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() || is_hwnd_cloaked(hwnd) {
            return false;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        (rect.right - rect.left) > 100 && (rect.bottom - rect.top) > 50
    }
}

/// One pass: hides every visible Windows keyboard. Returns `true` if one was visible.
#[cfg(target_os = "windows")]
fn hide_visible_windows_keyboard() -> bool {
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, PostMessageW, SetWindowPos, HWND_NOTOPMOST, SWP_HIDEWINDOW, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE,
    };

    const WM_CLOSE_MSG: u32 = 0x0010;
    const WM_SYSCOMMAND_MSG: u32 = 0x0112;
    const SC_CLOSE_CMD: usize = 0xF060;

    let hide = |hwnd: HWND| unsafe {
        // SWP_NOACTIVATE + SWP_HIDEWINDOW: hides it without ever taking focus from our window.
        let _ = SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        );
    };

    let mut found = false;
    let mut needs_toggle = false;
    unsafe {
        // TabTip.exe (Win 8 / 10)
        if let Ok(h) = FindWindowW(w!("IPTip_Main_Window"), PCWSTR::null()) {
            if keyboard_hwnd_shown(h) {
                found = true;
                let _ = PostMessageW(h, WM_SYSCOMMAND_MSG, WPARAM(SC_CLOSE_CMD), LPARAM(0));
                hide(h);
            }
        }
        // Classic On-Screen Keyboard
        if let Ok(h) = FindWindowW(w!("OSKMainClass"), PCWSTR::null()) {
            if keyboard_hwnd_shown(h) {
                found = true;
                let _ = PostMessageW(h, WM_CLOSE_MSG, WPARAM(0), LPARAM(0));
                hide(h);
            }
        }
        // TextInputHost.exe CoreWindow (Win 10 1803+ / Win 11): cannot be closed by a message
        if let Ok(h) = FindWindowW(
            w!("Windows.UI.Core.CoreWindow"),
            w!("Microsoft Text Input Application"),
        ) {
            if keyboard_hwnd_shown(h) {
                found = true;
                needs_toggle = true;
                hide(h);
            }
        }
    }

    if needs_toggle {
        // ITipInvocation::Toggle closes a keyboard that is open. Only while one is visible, at most every 700 ms
        // (calling it on a closed keyboard would OPEN it).
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if gap_elapsed(LAST_TOGGLE_MS.load(Ordering::Relaxed), now_ms, 700) {
            LAST_TOGGLE_MS.store(now_ms, Ordering::Relaxed);
            let _ = toggle_tip_once();
        }
    }
    found
}

/// COM `ITipInvocation::Toggle` on the desktop window (the documented way TabTip is opened / closed).
#[cfg(target_os = "windows")]
fn toggle_tip_once() -> bool {
    use std::ffi::c_void;
    use windows::core::{GUID, HRESULT};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    const CLSID_UIHOST_NO_LAUNCH: GUID = GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);
    const IID_ITIP_INVOCATION: GUID = GUID::from_u128(0x37c994e7_432b_4834_a2f7_dce1f13b834b);
    // CLSCTX_INPROC_HANDLER (0x2) | CLSCTX_LOCAL_SERVER (0x4)
    const CLSCTX_HANDLER_AND_LOCAL: u32 = 0x2 | 0x4;

    #[repr(C)]
    struct ITipInvocationVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        toggle: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    }

    #[repr(C)]
    struct ITipInvocationRaw {
        vtbl: *const ITipInvocationVtbl,
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoCreateInstance(
            rclsid: *const GUID,
            punkouter: *mut c_void,
            dwclscontext: u32,
            riid: *const GUID,
            ppv: *mut *mut c_void,
        ) -> HRESULT;
    }

    unsafe {
        let mut raw_ptr: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_UIHOST_NO_LAUNCH,
            std::ptr::null_mut(),
            CLSCTX_HANDLER_AND_LOCAL,
            &IID_ITIP_INVOCATION,
            &mut raw_ptr,
        );
        if hr.is_ok() && !raw_ptr.is_null() {
            let obj = raw_ptr as *mut ITipInvocationRaw;
            let vtbl = (*obj).vtbl;
            let toggle_hr = ((*vtbl).toggle)(raw_ptr, GetDesktopWindow());
            let _ = ((*vtbl).release)(raw_ptr);
            return toggle_hr.is_ok();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_invoke_values_are_all_zero() {
        assert!(TABLETTIP_AUTO_INVOKE_OFF.iter().all(|(_, v)| *v == 0));
        let names: Vec<&str> = TABLETTIP_AUTO_INVOKE_OFF.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"EnableDesktopModeAutoInvoke"));
        assert!(names.contains(&"TouchKeyboardTapInvoke"));
    }

    #[test]
    fn recognises_only_windows_keyboard_windows() {
        assert!(is_windows_keyboard_window("IPTip_Main_Window", ""));
        assert!(is_windows_keyboard_window("OSKMainClass", "Ekrandagi klaviatura"));
        assert!(is_windows_keyboard_window(
            "Windows.UI.Core.CoreWindow",
            "Microsoft Text Input Application"
        ));
        assert!(!is_windows_keyboard_window("Windows.UI.Core.CoreWindow", "Settings"));
        assert!(!is_windows_keyboard_window("SlintWindowClass", "Bari Biz"));
    }

    #[test]
    fn toggle_rate_limit() {
        assert!(gap_elapsed(0, 1_000, 700));
        assert!(!gap_elapsed(1_000, 1_500, 700));
        assert!(gap_elapsed(1_000, 1_700, 700));
        // clock went backwards: never panics, never fires
        assert!(!gap_elapsed(5_000, 1_000, 700));
    }
}
