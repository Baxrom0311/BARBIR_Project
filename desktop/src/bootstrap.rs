//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn stop_legacy_external_server() {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/IM", "baribiz-server.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

/// Cloud address handed to phones: the configured `sync_url` unless it is a loopback address (then the default
/// cloud). Reading it never writes the setting.
pub(crate) fn pairing_cloud_url(db: &Database) -> String {
    let stored = db.get_setting("sync_url").ok().flatten().unwrap_or_default();
    let t = stored.trim().trim_end_matches('/');
    let local = t.starts_with("http://127.0.0.1") || t.starts_with("http://localhost");
    if t.is_empty() || local {
        crate::db::DEFAULT_SERVER_URL.to_string()
    } else {
        t.to_string()
    }
}

pub(crate) fn prepare_qr_pairing_modal(ui: &MainWindow, state: &mut AppState, mode: i32) {
    let store_name = state
        .db
        .get_setting("store_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Bari Biz!".to_string());
    // Phones pair with the shop token when the license server issued one (legacy per-install token otherwise).
    let sync_token = state.db.effective_sync_token();

    let (qr_url, address_label, status_text, ready) = if mode == 0 {
        // The LAN server is shown to the phone only: the stored `sync_url` is the CLOUD address and is never
        // replaced by a local one (that would silently stop cloud push/pull).
        let running = state.sync_state.is_local_server_ready();
        let lan_ip = pairing::detect_lan_ip();
        let phone_url = format!("http://{lan_ip}:8080");
        let status = if running {
            "● Ichki Wi-Fi server tayyor — telefondan skanerlang".to_string()
        } else {
            "● Port 8080 band — boshqa ilovani yopib POS'ni qayta oching".to_string()
        };
        (
            phone_url.clone(),
            format!("Wi-Fi manzil: {lan_ip}:8080 (Avto-topish: faol)"),
            status,
            running,
        )
    } else {
        let cloud_url = pairing_cloud_url(&state.db);
        let online = state.sync_state.is_online();
        let status = if online {
            "● Bulut server ulangan — telefondan skanerlang".to_string()
        } else {
            "● Bulut manzili tayyor (pos.baribiz.uz)".to_string()
        };
        (
            cloud_url,
            "Bulut: pos.baribiz.uz".to_string(),
            status,
            online,
        )
    };

    let uri = pairing::build_pairing_uri(&qr_url, &sync_token, &store_name);
    if let Some(img) = pairing::render_qr_slint_image(&uri, 240) {
        ui.set_qr_image(img);
    }
    ui.set_qr_mode(mode);
    ui.set_qr_address_label(address_label.into());
    ui.set_qr_status_text(status_text.into());
    ui.set_qr_server_ready(ready);
    state.sync_state.trigger_now();
}

pub(crate) fn resolve_permanent_data_dir() -> PathBuf {
    // Always store the local SQLite database in %LOCALAPPDATA%\BariBiz (Windows 8/10/11 safe,
    // writable without Admin privileges, survives app updates, same DB from any shortcut!)
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let dir = PathBuf::from(local_app_data).join("BariBiz");
        if std::fs::create_dir_all(&dir).is_ok() {
            // One-time seamless migration if a legacy ./data/baribr.db exists locally
            let target_db = dir.join("baribiz.db");
            let legacy_db = std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("data")
                .join("baribr.db");
            if !target_db.exists() && legacy_db.exists() {
                let _ = std::fs::copy(&legacy_db, &target_db);
            }
            return dir;
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data")
}

const ACTIVATION_CODE_FILE: &str = "activation_code.txt";

/// Writes the per-install activation code to the data folder so the owner can read it: at first launch
/// and again when they ask to reset a forgotten PIN. Returns the file path on success.
pub(crate) fn write_activation_code_file(db: &Database, data_dir: &std::path::Path) -> Option<PathBuf> {
    let code = db.get_setting("shop_password").ok().flatten().filter(|c| !c.is_empty())?;
    let path = data_dir.join(ACTIVATION_CODE_FILE);
    let body = format!(
        "Bari Biz! aktivatsiya kodi: {code}\r\n(Kod bilan kirgandan keyin bu fayl avtomatik o'chiriladi)\r\n"
    );
    crate::fsutil::atomic_write(&path, body.as_bytes()).ok()?;
    Some(path)
}

pub(crate) fn remove_activation_code_file(data_dir: &std::path::Path) {
    let _ = std::fs::remove_file(data_dir.join(ACTIVATION_CODE_FILE));
}

/// The code the activation screen may show: only while the shop is NOT activated yet (first run). An activated
/// shop (forgotten PIN, lock screen) never shows it, so it cannot be read by anybody standing at the screen.
pub(crate) fn activation_code_to_show(shop_activated: bool, code: Option<String>) -> String {
    if shop_activated {
        return String::new();
    }
    code.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).unwrap_or_default()
}

/// The activation code as a small slip for the receipt printer (plain ASCII, centred, big digits).
pub(crate) fn activation_code_escpos(code: &str) -> Vec<u8> {
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).take(32).collect();
    let mut buf: Vec<u8> = vec![0x1B, 0x40, 0x1B, 0x61, 0x01];
    buf.extend_from_slice(b"Bari Biz! aktivatsiya kodi\n\n");
    buf.extend_from_slice(&[0x1D, 0x21, 0x11]); // double width and height
    buf.extend_from_slice(code.as_bytes());
    buf.extend_from_slice(&[0x1D, 0x21, 0x00]);
    buf.extend_from_slice(b"\n\nKodni sir saqlang.\nFaqat birinchi ishga tushirishda kerak.\n\n\n\n");
    buf.extend_from_slice(&[0x1D, 0x56, 0x42, 0x00]);
    buf
}

#[cfg(test)]
mod activation_hint_tests {
    use super::*;

    #[test]
    fn the_slip_carries_only_the_code_characters() {
        let b = activation_code_escpos("1234 5678\n\u{7}x");
        let text = String::from_utf8_lossy(&b).to_string();
        assert!(text.contains("12345678x"));
        assert!(!text.contains('\u{7}'));
        assert_eq!(&b[..2], &[0x1B, 0x40]);
        assert_eq!(&b[b.len() - 4..], &[0x1D, 0x56, 0x42, 0x00]);
    }

    #[test]
    fn the_code_is_shown_only_before_activation() {
        assert_eq!(activation_code_to_show(false, Some(" 12345678 ".into())), "12345678");
        assert_eq!(activation_code_to_show(true, Some("12345678".into())), "");
        assert_eq!(activation_code_to_show(false, None), "");
        assert_eq!(activation_code_to_show(false, Some("   ".into())), "");
    }
}
