use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static LAST_INVOKED_MS: AtomicU64 = AtomicU64::new(0);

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

/// Returns the current height (in physical screen pixels) of the native Windows Touch Keyboard
/// (`TextInputHost.exe`, `TabTip.exe`, `IFrameworkInputPane`, or `osk.exe`) if it is currently
/// visible on screen, or `0` when hidden. Ultra-fast (zero `EnumWindows`!).
pub fn get_windows_touch_keyboard_height_px() -> i32 {
    #[cfg(target_os = "windows")]
    {
        query_windows_keyboard_height_px()
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

#[cfg(target_os = "windows")]
fn query_windows_keyboard_height_px() -> i32 {
    use std::ffi::c_void;
    use windows::core::{w, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Com::{
        CoCreateInstance as WinCoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{FrameworkInputPane, IFrameworkInputPane};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetSystemMetrics, GetWindowLongW, GetWindowRect, IsWindowVisible, GWL_STYLE,
        SM_CYSCREEN,
    };

    const DWMWA_CLOAKED: u32 = 14;
    const WS_DISABLED_MASK: i32 = 0x0800_0000;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *mut c_void,
            cbattribute: u32,
        ) -> HRESULT;
    }

    let is_dwm_cloaked = |hwnd: HWND| -> bool {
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
    };

    unsafe {
        let screen_h = GetSystemMetrics(SM_CYSCREEN).max(600);
        let max_kb_h = (screen_h * 58) / 100;

        // 1. Official Windows IFrameworkInputPane::Location() (exact docked band rect on Win 8/10/11)
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(pane) = WinCoCreateInstance::<_, IFrameworkInputPane>(
            &FrameworkInputPane,
            None,
            CLSCTX_INPROC_SERVER,
        ) {
            if let Ok(rect) = pane.Location() {
                let h = rect.bottom - rect.top;
                if h > 80 && h < screen_h - 60 {
                    return h.min(max_kb_h);
                }
            }
        }

        // 2. Windows 10/11 IPTip_Main_Window (TabTip.exe)
        if let Ok(hwnd) = FindWindowW(w!("IPTip_Main_Window"), PCWSTR::null()) {
            if !hwnd.is_invalid()
                && IsWindowVisible(hwnd).as_bool()
                && !is_dwm_cloaked(hwnd)
                && (GetWindowLongW(hwnd, GWL_STYLE) & WS_DISABLED_MASK) == 0
            {
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_ok() {
                    let h = rect.bottom - rect.top;
                    if h > 80 {
                        return if h >= screen_h - 60 {
                            (screen_h * 48) / 100
                        } else {
                            h.min(max_kb_h)
                        };
                    }
                }
            }
        }

        // 3. Windows 10/11 TextInputHost CoreWindow ("Microsoft Text Input Application")
        if let Ok(hwnd) = FindWindowW(
            w!("Windows.UI.Core.CoreWindow"),
            w!("Microsoft Text Input Application"),
        ) {
            if !hwnd.is_invalid() && IsWindowVisible(hwnd).as_bool() && !is_dwm_cloaked(hwnd) {
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_ok() {
                    let h = rect.bottom - rect.top;
                    if h > 80 {
                        return if h >= screen_h - 60 {
                            (screen_h * 48) / 100
                        } else {
                            h.min(max_kb_h)
                        };
                    }
                }
            }
        }

        // 4. Classic On-Screen Keyboard (osk.exe)
        if let Ok(hwnd) = FindWindowW(w!("OSKMainClass"), PCWSTR::null()) {
            if !hwnd.is_invalid() && IsWindowVisible(hwnd).as_bool() {
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_ok() {
                    let h = rect.bottom - rect.top;
                    if h > 80 {
                        return h.min(max_kb_h);
                    }
                }
            }
        }
    }
    0
}

/// Opens the native Windows Touch Keyboard (`TabTip.exe` / `TextInputHost.exe`
/// via COM `ITipInvocation::Toggle`, with clean fallback to `osk.exe`)
/// asynchronously without blocking the UI thread.
///
/// Engineered specifically for Windows 8 / 8.1 / 10 / 11 (including Win11 24H2/26H2):
/// - Uses `CLSCTX_INPROC_HANDLER | CLSCTX_LOCAL_SERVER` (0x6) just like Chromium
/// - Checks DWM Cloaking (`DWMWA_CLOAKED`) + window rect so Win11 `TextInputHost.exe`
///   visibility is detected accurately (fixing `IFrameworkInputPane::Location()` returning 0)
/// - NEVER calls `ITipInvocation::Toggle()` twice in one request (prevents instant open->close!)
/// - Ensures our window is `HWND_NOTOPMOST` so Windows Touch Keyboard ALWAYS renders ON TOP
/// - Sets `EnableDesktopModeAutoInvoke = 1` & `TouchKeyboardTapInvoke = 1` in HKCU so
///   Windows allows Touch Keyboard even when a USB HID Barcode Scanner is connected.
pub fn open_windows_touch_keyboard() {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let prev = LAST_INVOKED_MS.load(Ordering::Relaxed);
    if now_ms.saturating_sub(prev) < 400 {
        return;
    }
    LAST_INVOKED_MS.store(now_ms, Ordering::Relaxed);

    #[cfg(target_os = "windows")]
    {
        std::thread::spawn(|| {
            invoke_windows_keyboard_worker();
        });
    }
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

#[cfg(target_os = "windows")]
fn invoke_windows_keyboard_worker() {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::time::Duration;
    use windows::core::{w, GUID, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Com::{
        CoCreateInstance as WinCoCreateInstance, CoInitializeEx, CoUninitialize,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_DWORD,
    };
    use windows::Win32::UI::Shell::{FrameworkInputPane, IFrameworkInputPane, ShellExecuteW};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetDesktopWindow, GetWindowLongW, GetWindowRect, IsWindowVisible,
        SetWindowPos, GWL_STYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNORMAL,
    };

    // Official Microsoft COM CLSID/IID for TabTip UIHostNoLaunch / ITipInvocation
    const CLSID_UIHOST_NO_LAUNCH: GUID = GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);
    const IID_ITIP_INVOCATION: GUID = GUID::from_u128(0x37c994e7_432b_4834_a2f7_dce1f13b834b);
    // Exact Chromium context flags: CLSCTX_INPROC_HANDLER (0x2) | CLSCTX_LOCAL_SERVER (0x4)
    const CLSCTX_HANDLER_AND_LOCAL: u32 = 0x2 | 0x4;
    const DWMWA_CLOAKED: u32 = 14;
    const WS_DISABLED_MASK: i32 = 0x0800_0000;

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

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *mut c_void,
            cbattribute: u32,
        ) -> HRESULT;
    }

    let is_dwm_cloaked = |hwnd: HWND| -> bool {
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
    };

    let has_visible_rect = |hwnd: HWND| -> bool {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect).is_ok() } {
            (rect.right - rect.left) > 100 && (rect.bottom - rect.top) > 50
        } else {
            false
        }
    };

    // 1. Ensure Windows 10/11 allows Touch Keyboard in Desktop Mode even with USB Barcode Scanner
    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\TabletTip\\1.7"),
            &mut hkey,
        )
        .is_ok()
        {
            let one: u32 = 1;
            let bytes = one.to_le_bytes();
            let _ = RegSetValueExW(
                hkey,
                w!("EnableDesktopModeAutoInvoke"),
                0,
                REG_DWORD,
                Some(&bytes),
            );
            let _ = RegSetValueExW(
                hkey,
                w!("TouchKeyboardTapInvoke"),
                0,
                REG_DWORD,
                Some(&bytes),
            );
            let _ = RegCloseKey(hkey);
        }
    }

    // 2. Make sure BariBiz window is NEVER topmost so Windows Touch Keyboard renders ON TOP
    for hwnd in list_current_process_visible_hwnds() {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

    let is_keyboard_visible = || -> bool {
        unsafe {
            // Check 1: Windows 11 modern TextInputHost.exe CoreWindow (must be uncloaked & non-empty)
            if let Ok(hwnd) = FindWindowW(
                w!("Windows.UI.Core.CoreWindow"),
                w!("Microsoft Text Input Application"),
            ) {
                if !hwnd.is_invalid()
                    && IsWindowVisible(hwnd).as_bool()
                    && !is_dwm_cloaked(hwnd)
                    && has_visible_rect(hwnd)
                {
                    return true;
                }
            }

            // Check 2: Windows 8 / 8.1 / 10 IFrameworkInputPane
            if let Ok(pane) = WinCoCreateInstance::<_, IFrameworkInputPane>(
                &FrameworkInputPane,
                None,
                CLSCTX_INPROC_SERVER,
            ) {
                if let Ok(rect) = pane.Location() {
                    if (rect.right - rect.left) > 100 && (rect.bottom - rect.top) > 50 {
                        return true;
                    }
                }
            }

            // Check 3: Windows 8 / 8.1 / 10 legacy IPTip_Main_Window
            if let Ok(hwnd) = FindWindowW(w!("IPTip_Main_Window"), PCWSTR::null()) {
                if !hwnd.is_invalid()
                    && IsWindowVisible(hwnd).as_bool()
                    && !is_dwm_cloaked(hwnd)
                    && (GetWindowLongW(hwnd, GWL_STYLE) & WS_DISABLED_MASK) == 0
                    && has_visible_rect(hwnd)
                {
                    return true;
                }
            }

            // Check 4: Classic On-Screen Keyboard (osk.exe)
            if let Ok(hwnd) = FindWindowW(w!("OSKMainClass"), PCWSTR::null()) {
                if !hwnd.is_invalid() && IsWindowVisible(hwnd).as_bool() {
                    return true;
                }
            }
        }
        false
    };

    let try_tip_toggle = || -> bool {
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
                let desktop = GetDesktopWindow();
                let toggle_hr = ((*vtbl).toggle)(raw_ptr, desktop);
                let _ = ((*vtbl).release)(raw_ptr);
                return toggle_hr.is_ok();
            }
        }
        false
    };

    let shell_open = |target: &str| {
        let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    };

    let raise_keyboard_above_app = || {
        unsafe {
            let candidates = [
                FindWindowW(
                    w!("Windows.UI.Core.CoreWindow"),
                    w!("Microsoft Text Input Application"),
                ),
                FindWindowW(w!("IPTip_Main_Window"), PCWSTR::null()),
                FindWindowW(w!("OSKMainClass"), PCWSTR::null()),
            ];
            for res in candidates {
                if let Ok(kb_hwnd) = res {
                    if !kb_hwnd.is_invalid() && IsWindowVisible(kb_hwnd).as_bool() {
                        let _ = SetWindowPos(
                            kb_hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }
                }
            }
        }
    };

    // Already visible? Do NOT toggle it closed — just raise it cleanly ABOVE BariBiz!
    if is_keyboard_visible() {
        raise_keyboard_above_app();
        if com_ok {
            unsafe { CoUninitialize() };
        }
        return;
    }

    // Step 1: Try COM ITipInvocation::Toggle ONCE.
    // CRITICAL: If Toggle returns S_OK, NEVER call Toggle a second time (it would immediately close it!).
    if try_tip_toggle() {
        std::thread::sleep(Duration::from_millis(120));
        raise_keyboard_above_app();
        if com_ok {
            unsafe { CoUninitialize() };
        }
        return;
    }

    // Step 2: TabTip COM server wasn't running yet -> launch TabTip.exe first, then Toggle ONCE.
    let mut tabtip_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(common) = std::env::var("CommonProgramFiles") {
        tabtip_candidates.push(
            PathBuf::from(common)
                .join("microsoft shared")
                .join("ink")
                .join("TabTip.exe"),
        );
    }
    tabtip_candidates.push(PathBuf::from(
        r"C:\Program Files\Common Files\microsoft shared\ink\TabTip.exe",
    ));
    tabtip_candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Common Files\microsoft shared\ink\TabTip.exe",
    ));

    let mut launched_ok = false;
    if let Some(tabtip) = tabtip_candidates.into_iter().find(|p| p.exists()) {
        shell_open(&tabtip.to_string_lossy());
        // Poll cleanly while TabTip cold-starts (handles both fast PCs and slower POS monoblocks).
        // CRITICAL: The instant is_keyboard_visible() OR try_tip_toggle() succeeds (S_OK), STOP!
        // Never call Toggle() a second time after S_OK or it would close the keyboard.
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(160));
            if is_keyboard_visible() || try_tip_toggle() {
                launched_ok = true;
                break;
            }
        }
    }

    // Step 3: Fallback to Windows classic On-Screen Keyboard (osk.exe) ONLY if TabTip completely failed
    if !launched_ok && !is_keyboard_visible() {
        shell_open("osk.exe");
        std::thread::sleep(Duration::from_millis(250));
    }
    raise_keyboard_above_app();

    if com_ok {
        unsafe { CoUninitialize() };
    }
}
