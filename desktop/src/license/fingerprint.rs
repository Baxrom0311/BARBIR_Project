//! Hashed hardware fingerprint. Raw identifiers never leave the PC: only SHA-256 digests are sent.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Cached = (Arc<BTreeMap<String, String>>, Instant);
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// A degraded result (PowerShell/CIM timed out, fewer than `MIN_FP_MATCH` parts) is retried after this.
const DEGRADED_RETRY: Duration = Duration::from_secs(30);

/// Collected once per process when healthy (can take a second or two on Windows because of
/// PowerShell/CIM). A degraded collection is never cached for good: one slow start (antivirus, slow
/// boot) must not lock the shop out for the whole session.
pub(crate) fn collect() -> Arc<BTreeMap<String, String>> {
    let mut guard = match CACHE.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some((fp, at)) = guard.as_ref() {
        if fp.len() >= super::state::MIN_FP_MATCH || at.elapsed() < DEGRADED_RETRY {
            return Arc::clone(fp);
        }
    }
    let fresh = Arc::new(hash_all(raw_components()));
    *guard = Some((Arc::clone(&fresh), Instant::now()));
    fresh
}

pub(crate) fn hash_all(raw: Vec<(&'static str, String)>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (field, value) in raw {
        if let Some(clean) = clean_value(&value) {
            out.insert(field.to_string(), hash(field, &clean));
        }
    }
    out
}

pub(crate) fn hash(field: &str, value: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"baribiz-fp|");
    h.update(field.as_bytes());
    h.update(b"|");
    h.update(value.as_bytes());
    super::guard::hex(&h.finalize())
}

/// Rejects the placeholder serials many OEM boards ship with (they would collide across machines).
pub(crate) fn clean_value(raw: &str) -> Option<String> {
    let v = raw.trim().trim_matches('"').trim().to_ascii_lowercase();
    if v.len() < 4 {
        return None;
    }
    const JUNK: [&str; 12] = [
        "to be filled by o.e.m.",
        "to be filled by oem",
        "default string",
        "none",
        "not specified",
        "not available",
        "system serial number",
        "system product name",
        "0123456789",
        "n/a",
        "unknown",
        "ffffffff-ffff-ffff-ffff-ffffffffffff",
    ];
    if JUNK.contains(&v.as_str()) || v.chars().all(|c| c == '0' || c == '-' || c == ':' || c == '.') {
        return None;
    }
    Some(v)
}

#[cfg(target_os = "macos")]
fn raw_components() -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Ok(o) = Command::new("ioreg").args(["-rd1", "-c", "IOPlatformExpertDevice"]).output() {
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        for line in text.lines() {
            if let Some(v) = quoted_value(line, "IOPlatformUUID") {
                out.push(("machine_guid", v));
            } else if let Some(v) = quoted_value(line, "IOPlatformSerialNumber") {
                out.push(("bios", v));
            }
        }
    }
    if let Ok(o) = Command::new("ifconfig").args(["en0", "ether"]).output() {
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        if let Some(mac) = text.split_whitespace().skip_while(|w| *w != "ether").nth(1) {
            out.push(("mac", mac.to_string()));
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn quoted_value(line: &str, key: &str) -> Option<String> {
    if !line.contains(&format!("\"{key}\"")) {
        return None;
    }
    let (_, rhs) = line.split_once('=')?;
    Some(rhs.trim().trim_matches('"').to_string())
}

#[cfg(windows)]
fn raw_components() -> Vec<(&'static str, String)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut out = Vec::new();

    if let Ok(o) = Command::new("reg")
        .args(["query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        if let Some(line) = text.lines().find(|l| l.contains("MachineGuid")) {
            if let Some(v) = line.split_whitespace().last() {
                out.push(("machine_guid", v.to_string()));
            }
        }
    }

    let script = "$ErrorActionPreference='SilentlyContinue';\
        'bios='+(Get-CimInstance Win32_BIOS).SerialNumber;\
        'cpu='+((Get-CimInstance Win32_Processor | Select-Object -First 1).ProcessorId);\
        'disk='+((Get-CimInstance Win32_DiskDrive | Select-Object -First 1).SerialNumber);\
        'mac='+((Get-NetAdapter -Physical | Where-Object Status -eq 'Up' | Sort-Object ifIndex | Select-Object -First 1).MacAddress)";
    if let Ok(o) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        for line in text.lines() {
            if let Some((k, v)) = line.trim().split_once('=') {
                let field = match k {
                    "bios" => "bios",
                    "cpu" => "cpu",
                    "disk" => "disk",
                    "mac" => "mac",
                    _ => continue,
                };
                out.push((field, v.to_string()));
            }
        }
    }
    out
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn raw_components() -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Ok(v) = std::fs::read_to_string("/etc/machine-id") {
        out.push(("machine_guid", v));
    }
    if let Ok(v) = std::fs::read_to_string("/sys/class/dmi/id/product_uuid") {
        out.push(("bios", v));
    }
    if let Ok(dir) = std::fs::read_dir("/sys/class/net") {
        let mut names: Vec<_> = dir.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        names.sort();
        for n in names.into_iter().filter(|n| n != "lo") {
            if let Ok(v) = std::fs::read_to_string(format!("/sys/class/net/{n}/address")) {
                out.push(("mac", v));
                break;
            }
        }
    }
    out
}
