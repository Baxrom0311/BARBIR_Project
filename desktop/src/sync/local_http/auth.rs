//! Embedded Wi-Fi sync server: auth (moved out of local_http.rs, no behaviour change).
#![allow(unused_imports)]
use super::*;

/// Failed-auth tracker per client IP: (failures in current window, window start).
pub(crate) static AUTH_FAILURES: Mutex<Option<HashMap<IpAddr, (u32, Instant)>>> = Mutex::new(None);

pub(crate) const AUTH_FAIL_LIMIT: u32 = 10;
pub(crate) const AUTH_FAIL_WINDOW_SECS: u64 = 60;

pub(crate) fn auth_is_blocked(ip: IpAddr) -> bool {
    let mut guard = AUTH_FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    match map.get(&ip) {
        Some((count, since)) if since.elapsed().as_secs() < AUTH_FAIL_WINDOW_SECS => *count >= AUTH_FAIL_LIMIT,
        Some(_) => {
            map.remove(&ip);
            false
        }
        None => false,
    }
}

pub(crate) fn auth_record_failure(ip: IpAddr) {
    let mut guard = AUTH_FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() > 4096 {
        map.retain(|_, (_, since)| since.elapsed().as_secs() < AUTH_FAIL_WINDOW_SECS);
    }
    let entry = map.entry(ip).or_insert((0, Instant::now()));
    if entry.1.elapsed().as_secs() >= AUTH_FAIL_WINDOW_SECS {
        *entry = (0, Instant::now());
    }
    entry.0 += 1;
}

pub(crate) fn auth_record_success(ip: IpAddr) {
    let mut guard = AUTH_FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(map) = guard.as_mut() {
        map.remove(&ip);
    }
}
