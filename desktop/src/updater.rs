use crate::db::Database;
use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{debug, info, warn};

const GITHUB_RELEASES_LATEST: &str =
    "https://api.github.com/repos/Baxrom0311/BARBIR_Project/releases/latest";

/// Ed25519 public key (base64 of the raw 32 bytes) that update signatures are checked against.
/// EMPTY by default: signature checking is enforced only once the owner puts a key here (see docs/RELEASING.md).
/// The signed message is `<sha256 hex lowercase>:<version without leading v>`; the signature is base64 of the raw 64 bytes.
pub const UPDATE_PUBKEY: &str = "";

const PREV_EXE: &str = "BariBiz_prev.exe";
const OLD_EXE: &str = "BariBiz_old.exe";
const BAD_EXE: &str = "BariBiz_bad.exe";
const MARKER_FILE: &str = "update_marker.json";
/// A start within this many seconds of the previous start of a not-yet-confirmed update counts as a rapid restart.
const RAPID_WINDOW_SECS: i64 = 180;
/// Rapid restarts of an unconfirmed update before the previous exe is restored automatically.
const MAX_RAPID_RESTARTS: u32 = 3;
/// The new version is confirmed healthy (marker and old files removed) after running this long.
const HEALTHY_AFTER_SECS: u64 = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateSource {
    GoServer,
    GitHub,
}

#[derive(Debug, Clone)]
pub struct AvailableUpdate {
    pub version: String,
    pub download_url: String,
    pub sha256: Option<String>,
    /// Base64 Ed25519 signature over `<sha256>:<version>` (checked when `UPDATE_PUBKEY` is set).
    pub signature: Option<String>,
    #[allow(dead_code)]
    pub changelog: String,
    #[allow(dead_code)]
    pub mandatory: bool,
    pub source: UpdateSource,
}

#[derive(Clone)]
pub struct UpdaterState {
    pub available: Arc<Mutex<Option<AvailableUpdate>>>,
    notify: Arc<Notify>,
}

impl Default for UpdaterState {
    fn default() -> Self {
        Self {
            available: Arc::new(Mutex::new(None)),
            notify: Arc::new(Notify::new()),
        }
    }
}

impl UpdaterState {
    pub fn get_available(&self) -> Option<AvailableUpdate> {
        self.available.lock().ok().and_then(|g| g.clone())
    }

    /// Wakes the background update checker immediately (called when POS transitions Offline -> Online).
    pub fn trigger_check(&self) {
        self.notify.notify_one();
    }
}

#[derive(Deserialize)]
struct ServerUpdateManifest {
    version: String,
    download_url: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    signature: String,
    #[serde(default)]
    changelog: String,
    #[serde(default)]
    mandatory: bool,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// True when both URLs share scheme + host + port (so a bearer token is never sent to a foreign host).
fn same_host(a: &str, b: &str) -> bool {
    match (reqwest::Url::parse(a), reqwest::Url::parse(b)) {
        (Ok(x), Ok(y)) => {
            x.scheme() == y.scheme()
                && x.host_str().is_some()
                && x.host_str() == y.host_str()
                && x.port_or_known_default() == y.port_or_known_default()
        }
        _ => false,
    }
}

/// Spawns a silent non-blocking OTA update checker:
/// 1. Checks your own Go Sync Server (`GET /api/v1/updates/latest`) first.
/// 2. Falls back to GitHub Releases if the Go server has no newer build.
/// 3. Wakes IMMEDIATELY whenever POS transitions Offline -> Online (`state.trigger_check()`).
pub fn spawn_update_checker(db: Database, state: UpdaterState) {
    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .user_agent(format!("BariBiz-POS/{}", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(10))
            .build()
        {
            Ok(c) => c,
            Err(_) => return,
        };

        // Wait briefly after startup so POS launch is 100% instant
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(10)) => {}
            _ = state.notify.notified() => {}
        }

        let mut ticker = tokio::time::interval(Duration::from_secs(3600));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            check_once(&client, &db, &state).await;
            tokio::select! {
                _ = ticker.tick() => {}
                _ = state.notify.notified() => {
                    debug!("OTA yangilanish tekshiruvi onlayn o'tish orqali ishga tushdi");
                }
            }
        }
    });
}

async fn check_once(client: &reqwest::Client, db: &Database, state: &UpdaterState) {
    let current = env!("CARGO_PKG_VERSION");

    // 1. Primary source: Bari Biz! Go Server OTA endpoint
    if let Some(upd) = check_go_server(client, db, current).await {
        info!(
            current = current,
            latest = %upd.version,
            "Go Serverdan yangi BariBiz OTA versiyasi topildi"
        );
        if let Ok(mut guard) = state.available.lock() {
            *guard = Some(upd);
        }
        return;
    }

    // 2. Fallback source: GitHub Releases
    if let Some(upd) = check_github_release(client, current).await {
        info!(
            current = current,
            latest = %upd.version,
            "GitHub Releases orqali yangi BariBiz versiyasi topildi"
        );
        if let Ok(mut guard) = state.available.lock() {
            *guard = Some(upd);
        }
    }
}

async fn check_go_server(
    client: &reqwest::Client,
    db: &Database,
    current: &str,
) -> Option<AvailableUpdate> {
    let sync_url = db.get_setting("sync_url").ok().flatten()?;
    let sync_url = sync_url.trim().trim_end_matches('/');
    if sync_url.is_empty() {
        return None;
    }
    let sync_token = db.effective_sync_token();

    let url = format!("{sync_url}/api/v1/updates/latest");
    let mut req = client.get(&url);
    if !sync_token.trim().is_empty() {
        req = req.bearer_auth(sync_token.trim());
    }

    let resp = match req.send().await {
        Ok(r) if r.status().as_u16() == 200 => r,
        Ok(r) => {
            debug!(status = %r.status(), "Go OTA manifest yo'q yoki o'tkazib yuborildi");
            return None;
        }
        Err(err) => {
            debug!(error = %err, "Go OTA tekshiruvi oflayn");
            return None;
        }
    };

    let manifest = resp.json::<ServerUpdateManifest>().await.ok()?;
    let latest = manifest.version.trim().trim_start_matches('v');
    if !is_newer_version(latest, current) || manifest.download_url.trim().is_empty() {
        return None;
    }

    // SECURITY: an update without a SHA-256 digest is never offered (it could not be verified),
    // and the binary must be served by the SAME host as the sync server (the bearer token is sent to it).
    let sha = manifest.sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&sha) {
        warn!("Go OTA manifestida SHA-256 yo'q yoki noto'g'ri — yangilanish rad etildi");
        return None;
    }
    if !same_host(sync_url, manifest.download_url.trim()) {
        warn!("OTA download_url sync serveridan boshqa hostga ishora qiladi — yangilanish rad etildi");
        return None;
    }
    let signature = Some(manifest.signature.trim().to_string()).filter(|s| !s.is_empty());
    if let Err(err) = verify_update_signature(UPDATE_PUBKEY, &sha, latest, signature.as_deref()) {
        warn!(error = %err, "Go OTA imzosi tekshiruvdan o'tmadi — yangilanish rad etildi");
        return None;
    }
    Some(AvailableUpdate {
        version: latest.to_string(),
        download_url: manifest.download_url.trim().to_string(),
        sha256: Some(sha),
        signature,
        changelog: manifest.changelog,
        mandatory: manifest.mandatory,
        source: UpdateSource::GoServer,
    })
}

async fn fetch_text(client: &reqwest::Client, url: &str) -> Option<String> {
    client.get(url).send().await.ok()?.text().await.ok()
}

async fn check_github_release(
    client: &reqwest::Client,
    current: &str,
) -> Option<AvailableUpdate> {
    let resp = match client.get(GITHUB_RELEASES_LATEST).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            debug!(status = %r.status(), "GitHub release check skipped");
            return None;
        }
        Err(err) => {
            debug!(error = %err, "Offline — GitHub update check skipped");
            return None;
        }
    };

    let release = resp.json::<GithubRelease>().await.ok()?;
    let latest = release.tag_name.trim_start_matches('v').trim();
    if !is_newer_version(latest, current) {
        return None;
    }

    let exe_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("BariBiz.exe"))?;
    // SECURITY: GitHub releases must publish a `BariBiz.exe.sha256` asset; without it the update is ignored.
    let sha_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("BariBiz.exe.sha256"))?;
    let sha_text = client
        .get(&sha_asset.browser_download_url)
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;
    let sha = sha_text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !is_valid_sha256_hex(&sha) {
        return None;
    }
    // Optional `BariBiz.exe.sig` asset (base64 Ed25519 signature), required only when a public key is configured.
    let signature = match release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("BariBiz.exe.sig"))
    {
        Some(asset) => fetch_text(client, &asset.browser_download_url)
            .await
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty()),
        None => None,
    };
    if let Err(err) = verify_update_signature(UPDATE_PUBKEY, &sha, latest, signature.as_deref()) {
        warn!(error = %err, "GitHub OTA imzosi tekshiruvdan o'tmadi — yangilanish rad etildi");
        return None;
    }

    Some(AvailableUpdate {
        version: latest.to_string(),
        download_url: exe_asset.browser_download_url.clone(),
        sha256: Some(sha),
        signature,
        changelog: release.body,
        mandatory: false,
        source: UpdateSource::GitHub,
    })
}

/// Downloads the new `BariBiz.exe`, verifies SHA-256 digest (when provided),
/// safely swaps the running binary on Windows with automatic rollback,
/// and launches the updated executable without touching `%LOCALAPPDATA%\BariBiz\baribiz.db`.
///
/// `backup_db` is called after the download is verified and BEFORE the swap (it must write a database backup);
/// when it fails the update is aborted and nothing is replaced.
pub fn download_and_install_update(
    update: &AvailableUpdate,
    bearer_token: Option<&str>,
    backup_db: &dyn Fn() -> Result<(), String>,
) -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "O'rnatish papkasi topilmadi".to_string())?;

    let new_exe = install_dir.join("BariBiz_new.exe");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("runtime: {e}"))?;

    let token_owned = bearer_token.map(|s| s.trim().to_string());
    let is_go_server = update.source == UpdateSource::GoServer;

    let bytes = rt.block_on(async {
        let client = reqwest::Client::builder()
            .user_agent(format!("BariBiz-POS/{}", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| e.to_string())?;
        let mut req = client.get(&update.download_url);
        if is_go_server {
            if let Some(tok) = token_owned.as_deref() {
                if !tok.is_empty() {
                    req = req.bearer_auth(tok);
                }
            }
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("Yuklash xatosi: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Server javobi: {}", resp.status()));
        }
        resp.bytes()
            .await
            .map_err(|e| format!("Oqim xatosi: {e}"))
    })?;

    if bytes.len() < 1_000_000 {
        return Err("Yuklangan fayl noto'g'ri yoki to'liq emas".into());
    }

    // SHA-256 is MANDATORY: never install an unverified binary.
    let Some(expected_sha) = update.sha256.as_deref().filter(|s| is_valid_sha256_hex(s)) else {
        return Err("Yangilanish SHA-256 nazoratisiz — o'rnatish rad etildi".into());
    };
    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(expected_sha) {
        return Err(format!(
            "SHA-256 xavfsizlik tekshiruvi mos kelmadi! Kutilgan: {}, Olingan: {}",
            expected_sha, actual
        ));
    }

    // Authenticity: when a public key is compiled in, the signature over sha256+version must verify.
    verify_update_signature(UPDATE_PUBKEY, expected_sha, &update.version, update.signature.as_deref())?;

    std::fs::write(&new_exe, &bytes).map_err(|e| format!("Fayl yozish xatosi: {e}"))?;

    // Database backup BEFORE the swap: a bad build must never cost the shop its data.
    if let Err(err) = backup_db() {
        let _ = std::fs::remove_file(&new_exe);
        return Err(format!("Yangilashdan oldin zaxira nusxa olinmadi: {err}"));
    }

    // Windows allows renaming a currently running executable. The previous exe is kept as BariBiz_prev.exe.
    install_swap(&current_exe, &new_exe)?;
    let marker = UpdateMarker {
        version: update.version.clone(),
        installed_at: unix_now(),
        last_start: 0,
        rapid_restarts: 0,
    };
    if let Err(err) = write_marker(install_dir, &marker) {
        warn!(error = %err, "Yangilanish belgisi yozilmadi (avtomatik qaytarish ishlamaydi)");
    }

    let _ = std::process::Command::new(&current_exe).spawn();
    Ok(current_exe)
}

/// Checks the Ed25519 signature of an update. With an empty `pubkey_b64` nothing is enforced (key not configured yet).
/// With a key, a missing/malformed/wrong signature is an error. Signed message: `<sha256 hex>:<version>`.
pub fn verify_update_signature(
    pubkey_b64: &str,
    sha256_hex: &str,
    version: &str,
    signature_b64: Option<&str>,
) -> Result<(), String> {
    let pubkey = pubkey_b64.trim();
    if pubkey.is_empty() {
        return Ok(());
    }
    let sig_text = signature_b64
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Yangilanish imzosi yo'q — o'rnatish rad etildi".to_string())?;
    let engine = base64::engine::general_purpose::STANDARD;
    let key_bytes = engine
        .decode(pubkey)
        .map_err(|_| "Yangilanish ochiq kaliti noto'g'ri".to_string())?;
    let key_arr: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| "Yangilanish ochiq kaliti noto'g'ri".to_string())?;
    let key = VerifyingKey::from_bytes(&key_arr)
        .map_err(|_| "Yangilanish ochiq kaliti noto'g'ri".to_string())?;
    let sig_bytes = engine
        .decode(sig_text)
        .map_err(|_| "Yangilanish imzosi noto'g'ri formatda".to_string())?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "Yangilanish imzosi noto'g'ri formatda".to_string())?;
    let message = update_signed_message(sha256_hex, version);
    key.verify(message.as_bytes(), &Signature::from_bytes(&sig_arr))
        .map_err(|_| "Yangilanish imzosi tasdiqlanmadi — o'rnatish rad etildi".to_string())
}

/// The exact bytes that are signed: lowercase sha256 hex, a colon, the version without a leading `v`.
pub fn update_signed_message(sha256_hex: &str, version: &str) -> String {
    format!(
        "{}:{}",
        sha256_hex.trim().to_ascii_lowercase(),
        version.trim().trim_start_matches('v')
    )
}

/// The UI asks this before starting an update: never swap the exe while a receipt is open or a sale is being paid.
/// `cart_lines` = lines in ANY open (held or active) receipt, `checkout_in_progress` = payment dialog / printing.
#[allow(dead_code)]
pub fn update_allowed(cart_lines: usize, checkout_in_progress: bool) -> Result<(), &'static str> {
    if checkout_in_progress {
        return Err("To'lov jarayonida yangilab bo'lmaydi. Avval savdoni yakunlang.");
    }
    if cart_lines > 0 {
        return Err("Ochiq chek bor. Avval chekni yakunlang yoki bekor qiling, keyin yangilang.");
    }
    Ok(())
}

fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

// ---------------------------------------------------------------------------------------------
// Rollback state machine. Files live next to the running exe:
//   BariBiz.exe          the running (new) version
//   BariBiz_prev.exe     the version before the last update (kept until the next update)
//   update_marker.json   present while the new version is NOT yet confirmed healthy
//   BariBiz_bad.exe      the failed version after an automatic rollback (removed once healthy)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UpdateMarker {
    pub version: String,
    pub installed_at: i64,
    /// Unix time of the latest start of the unconfirmed version (0 = never started yet).
    pub last_start: i64,
    pub rapid_restarts: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupDecision {
    /// No update is pending confirmation.
    Healthy,
    /// A new version is running but not confirmed yet.
    Pending,
    /// The new version crash-loops: restore the previous exe.
    Rollback,
}

fn marker_path(dir: &Path) -> PathBuf {
    dir.join(MARKER_FILE)
}

fn read_marker(dir: &Path) -> Option<UpdateMarker> {
    let text = std::fs::read_to_string(marker_path(dir)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_marker(dir: &Path, marker: &UpdateMarker) -> Result<(), String> {
    let text = serde_json::to_string(marker).map_err(|e| e.to_string())?;
    std::fs::write(marker_path(dir), text).map_err(|e| e.to_string())
}

/// Renames `current_exe` to `BariBiz_prev.exe` and puts `new_exe` in its place; restores on failure.
pub(crate) fn install_swap(current_exe: &Path, new_exe: &Path) -> Result<(), String> {
    let prev = current_exe.with_file_name(PREV_EXE);
    if prev.exists() {
        std::fs::remove_file(&prev)
            .map_err(|e| format!("Eski zaxira faylini o'chirishda xato: {e}"))?;
    }
    std::fs::rename(current_exe, &prev)
        .map_err(|e| format!("Eski faylni almashtirishda xato: {e}"))?;
    if let Err(err) = std::fs::rename(new_exe, current_exe) {
        let _ = std::fs::rename(&prev, current_exe);
        warn!(error = %err, "Yangilash bekor qilindi (rollback)");
        return Err(format!("Yangi faylni joylashtirishda xato: {err}"));
    }
    Ok(())
}

/// Called at every start: decides whether an unconfirmed update crash-loops. Updates the marker.
pub(crate) fn startup_decision(dir: &Path, now: i64) -> StartupDecision {
    // An update made by an older updater left BariBiz_old.exe and no marker: adopt it as the previous exe.
    if read_marker(dir).is_none() {
        let old = dir.join(OLD_EXE);
        let prev = dir.join(PREV_EXE);
        if old.exists() && !prev.exists() && std::fs::rename(&old, &prev).is_ok() {
            let adopted = UpdateMarker {
                version: "legacy".to_string(),
                installed_at: now,
                last_start: 0,
                rapid_restarts: 0,
            };
            let _ = write_marker(dir, &adopted);
        }
    }
    let Some(mut marker) = read_marker(dir) else {
        return StartupDecision::Healthy;
    };
    if marker.last_start > 0 && now - marker.last_start <= RAPID_WINDOW_SECS {
        marker.rapid_restarts = marker.rapid_restarts.saturating_add(1);
    } else {
        marker.rapid_restarts = 0;
    }
    marker.last_start = now;
    if marker.rapid_restarts >= MAX_RAPID_RESTARTS && dir.join(PREV_EXE).exists() {
        return StartupDecision::Rollback;
    }
    let _ = write_marker(dir, &marker);
    StartupDecision::Pending
}

/// Puts `BariBiz_prev.exe` back in place of the failed `current_exe` and clears the marker.
pub(crate) fn restore_previous(current_exe: &Path) -> Result<(), String> {
    let dir = current_exe
        .parent()
        .ok_or_else(|| "O'rnatish papkasi topilmadi".to_string())?;
    let prev = dir.join(PREV_EXE);
    if !prev.exists() {
        return Err("Oldingi versiya fayli topilmadi".to_string());
    }
    let bad = dir.join(BAD_EXE);
    if bad.exists() {
        let _ = std::fs::remove_file(&bad);
    }
    std::fs::rename(current_exe, &bad)
        .map_err(|e| format!("Buzilgan versiyani chetga olishda xato: {e}"))?;
    if let Err(err) = std::fs::rename(&prev, current_exe) {
        let _ = std::fs::rename(&bad, current_exe);
        return Err(format!("Oldingi versiyani qaytarishda xato: {err}"));
    }
    let _ = std::fs::remove_file(marker_path(dir));
    Ok(())
}

/// The new version ran healthy long enough: drop the marker and the leftovers (the previous exe stays).
pub(crate) fn confirm_healthy(dir: &Path) {
    let _ = std::fs::remove_file(marker_path(dir));
    let _ = std::fs::remove_file(dir.join(OLD_EXE));
    let _ = std::fs::remove_file(dir.join(BAD_EXE));
}

/// First thing in `main()`. Returns `true` when the previous version was restored and relaunched:
/// the caller must return immediately. Otherwise starts the 10 minute health timer of a pending update.
pub fn startup_update_check() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent().map(Path::to_path_buf) else {
        return false;
    };
    match startup_decision(&dir, unix_now()) {
        StartupDecision::Healthy => false,
        StartupDecision::Pending => {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(HEALTHY_AFTER_SECS));
                confirm_healthy(&dir);
            });
            false
        }
        StartupDecision::Rollback => match restore_previous(&exe) {
            Ok(()) => {
                warn!("Yangi versiya qayta-qayta to'xtadi — oldingi versiya tiklandi");
                let _ = std::process::Command::new(&exe).spawn();
                true
            }
            Err(err) => {
                warn!(error = %err, "Oldingi versiyani tiklab bo'lmadi");
                false
            }
        },
    }
}

fn is_newer_version(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let mut parts = s.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(latest) > parse(current)
}

/// Zero-dependency pure-Rust FIPS 180-4 SHA-256 hex digest for verifying OTA binaries offline.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_sha_and_host_guards() {
        assert!(super::is_valid_sha256_hex(&"a".repeat(64)));
        assert!(!super::is_valid_sha256_hex("abc"));
        assert!(super::same_host("https://pos.baribiz.uz", "https://pos.baribiz.uz/api/v1/updates/download/BariBiz.exe"));
        assert!(!super::same_host("https://pos.baribiz.uz", "https://evil.example/BariBiz.exe"));
        assert!(!super::same_host("https://pos.baribiz.uz", "http://pos.baribiz.uz/x"));
    }

    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("1.0.1", "1.0.0"));
        assert!(is_newer_version("1.2.0", "1.1.9"));
        assert!(!is_newer_version("1.0.0", "1.0.0"));
        assert!(!is_newer_version("0.9.9", "1.0.0"));
    }

    #[test]
    fn test_sha256_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    // ---- signature verification ----

    fn test_keys(seed: u8) -> (ed25519_dalek::SigningKey, String) {
        let sk = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let pk = base64::engine::general_purpose::STANDARD.encode(sk.verifying_key().to_bytes());
        (sk, pk)
    }

    fn sign_update(sk: &ed25519_dalek::SigningKey, sha: &str, version: &str) -> String {
        use ed25519_dalek::Signer;
        let sig = sk.sign(update_signed_message(sha, version).as_bytes());
        base64::engine::general_purpose::STANDARD.encode(sig.to_bytes())
    }

    #[test]
    fn signature_not_enforced_without_a_configured_key() {
        let sha = "a".repeat(64);
        assert!(verify_update_signature("", &sha, "1.1.0", None).is_ok());
        assert!(verify_update_signature("  ", &sha, "1.1.0", Some("garbage")).is_ok());
        assert_eq!(UPDATE_PUBKEY, "", "ship with the key empty until the owner creates it");
    }

    #[test]
    fn signature_valid_and_tamper_detected() {
        let (sk, pk) = test_keys(7);
        let sha = "ab".repeat(32);
        let sig = sign_update(&sk, &sha, "1.1.0");
        assert!(verify_update_signature(&pk, &sha, "1.1.0", Some(&sig)).is_ok());
        // leading v and hex case do not matter
        assert!(verify_update_signature(&pk, &sha.to_uppercase(), "v1.1.0", Some(&sig)).is_ok());
        // another version, another digest, missing/garbage signature, other key
        assert!(verify_update_signature(&pk, &sha, "1.1.1", Some(&sig)).is_err());
        assert!(verify_update_signature(&pk, &"cd".repeat(32), "1.1.0", Some(&sig)).is_err());
        assert!(verify_update_signature(&pk, &sha, "1.1.0", None).is_err());
        assert!(verify_update_signature(&pk, &sha, "1.1.0", Some("")).is_err());
        assert!(verify_update_signature(&pk, &sha, "1.1.0", Some("not base64 !!")).is_err());
        assert!(verify_update_signature(&pk, &sha, "1.1.0", Some("AAAA")).is_err());
        let (_, other_pk) = test_keys(8);
        assert!(verify_update_signature(&other_pk, &sha, "1.1.0", Some(&sig)).is_err());
        // a malformed configured key never lets an update through
        assert!(verify_update_signature("AAAA", &sha, "1.1.0", Some(&sig)).is_err());
    }

    // ---- update_allowed ----

    #[test]
    fn update_refused_during_open_cart_or_checkout() {
        assert!(update_allowed(0, false).is_ok());
        assert!(update_allowed(3, false).is_err());
        assert!(update_allowed(0, true).is_err());
        assert!(update_allowed(2, true).is_err());
    }

    // ---- rollback state machine ----

    fn temp_install_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("baribiz-upd-{tag}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap_or_default()
    }

    #[test]
    fn install_swap_keeps_previous_exe() {
        let dir = temp_install_dir("swap");
        let cur = dir.join("BariBiz.exe");
        let new = dir.join("BariBiz_new.exe");
        std::fs::write(&cur, "v1").expect("write");
        std::fs::write(&new, "v2").expect("write");
        install_swap(&cur, &new).expect("swap");
        assert_eq!(read(&cur), "v2");
        assert_eq!(read(&dir.join(PREV_EXE)), "v1");
        assert!(!new.exists());
        // a second update replaces the previous exe with the one that was running
        std::fs::write(&new, "v3").expect("write");
        install_swap(&cur, &new).expect("swap2");
        assert_eq!(read(&cur), "v3");
        assert_eq!(read(&dir.join(PREV_EXE)), "v2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_swap_failure_restores_current() {
        let dir = temp_install_dir("swapfail");
        let cur = dir.join("BariBiz.exe");
        std::fs::write(&cur, "v1").expect("write");
        // the new file does not exist: the second rename fails and the first one is undone
        let missing = dir.join("BariBiz_new.exe");
        assert!(install_swap(&cur, &missing).is_err());
        assert_eq!(read(&cur), "v1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn healthy_start_without_marker_does_nothing() {
        let dir = temp_install_dir("nomarker");
        assert_eq!(startup_decision(&dir, 1_000), StartupDecision::Healthy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn pending_marker(dir: &Path) {
        let m = UpdateMarker { version: "1.1.0".into(), installed_at: 1, last_start: 0, rapid_restarts: 0 };
        write_marker(dir, &m).expect("marker");
    }

    #[test]
    fn crash_loop_triggers_rollback_and_restores_previous_exe() {
        let dir = temp_install_dir("loop");
        let cur = dir.join("BariBiz.exe");
        std::fs::write(&cur, "new-broken").expect("write");
        std::fs::write(dir.join(PREV_EXE), "old-good").expect("write");
        pending_marker(&dir);

        let t = 10_000;
        assert_eq!(startup_decision(&dir, t), StartupDecision::Pending);
        assert_eq!(startup_decision(&dir, t + 20), StartupDecision::Pending);
        assert_eq!(startup_decision(&dir, t + 40), StartupDecision::Pending);
        assert_eq!(startup_decision(&dir, t + 60), StartupDecision::Rollback);

        restore_previous(&cur).expect("restore");
        assert_eq!(read(&cur), "old-good");
        assert_eq!(read(&dir.join(BAD_EXE)), "new-broken");
        assert!(read_marker(&dir).is_none());
        assert_eq!(startup_decision(&dir, t + 80), StartupDecision::Healthy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spaced_out_starts_never_roll_back() {
        let dir = temp_install_dir("spaced");
        std::fs::write(dir.join(PREV_EXE), "old-good").expect("write");
        pending_marker(&dir);
        let mut t = 50_000;
        for _ in 0..10 {
            assert_eq!(startup_decision(&dir, t), StartupDecision::Pending);
            t += RAPID_WINDOW_SECS + 60;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_rollback_without_a_previous_exe() {
        let dir = temp_install_dir("noprev");
        pending_marker(&dir);
        let t = 70_000;
        for i in 0..6 {
            assert_eq!(startup_decision(&dir, t + i * 5), StartupDecision::Pending);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn confirm_healthy_clears_marker_but_keeps_previous_exe() {
        let dir = temp_install_dir("confirm");
        std::fs::write(dir.join(PREV_EXE), "old-good").expect("write");
        std::fs::write(dir.join(OLD_EXE), "legacy").expect("write");
        std::fs::write(dir.join(BAD_EXE), "bad").expect("write");
        pending_marker(&dir);
        confirm_healthy(&dir);
        assert!(read_marker(&dir).is_none());
        assert!(!dir.join(OLD_EXE).exists());
        assert!(!dir.join(BAD_EXE).exists());
        assert!(dir.join(PREV_EXE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_exe_is_not_deleted_at_start_but_adopted_as_previous() {
        let dir = temp_install_dir("legacy");
        std::fs::write(dir.join(OLD_EXE), "legacy-good").expect("write");
        assert_eq!(startup_decision(&dir, 90_000), StartupDecision::Pending);
        assert_eq!(read(&dir.join(PREV_EXE)), "legacy-good");
        assert!(!dir.join(OLD_EXE).exists());
        assert!(read_marker(&dir).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_without_previous_exe_fails_cleanly() {
        let dir = temp_install_dir("noprev2");
        let cur = dir.join("BariBiz.exe");
        std::fs::write(&cur, "only").expect("write");
        assert!(restore_previous(&cur).is_err());
        assert_eq!(read(&cur), "only");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_text_has_version_and_sha() {
        let t = crate::diagnostics::app_version_text();
        assert!(t.starts_with(&format!("v{}", env!("CARGO_PKG_VERSION"))));
        assert!(t.contains('(') && t.ends_with(')'));
    }
}
