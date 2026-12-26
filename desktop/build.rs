use std::path::PathBuf;
use std::process::Command;

fn main() {
    stamp_version();
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    if let Err(err) = slint_build::compile_with_config("ui/main.slint", config) {
        panic!("Slint UI compilation failed: {err}");
    }

    #[cfg(target_os = "windows")]
    embed_windows_icon();
}

#[cfg(target_os = "windows")]
fn embed_windows_icon() {
    println!("cargo:rerun-if-changed=assets/baribiz.rc");
    println!("cargo:rerun-if-changed=assets/baribiz.ico");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_else(|_| ".".into()));
    let res_file = out_dir.join("baribiz.res");

    let rc_exe = find_rc_exe();
    let status = Command::new(&rc_exe)
        .args(["/nologo", "/fo"])
        .arg(&res_file)
        .arg("assets/baribiz.rc")
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
        Ok(s) => {
            println!("cargo:warning=rc.exe exited with {s}, icon not embedded");
        }
        Err(err) => {
            println!("cargo:warning=Could not invoke rc.exe ({err}), icon not embedded");
        }
    }
}

#[cfg(target_os = "windows")]
fn find_rc_exe() -> PathBuf {
    let kits_root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(&kits_root) {
        let mut versions: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for dir in versions.into_iter().rev() {
            let candidate = dir.join("x64").join("rc.exe");
            if candidate.exists() {
                return candidate;
            }
        }
    }
    PathBuf::from("rc.exe")
}

/// Embeds the git short sha and the build date (`BARIBIZ_GIT_SHA`, `BARIBIZ_BUILD_DATE`) so a support call
/// can tell exactly which build runs. Without git or a `.git` folder the sha is "unknown": never fails the build.
fn stamp_version() {
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    for head in ["../.git/HEAD", ".git/HEAD"] {
        if std::path::Path::new(head).exists() {
            println!("cargo:rerun-if-changed={head}");
        }
    }
    println!("cargo:rustc-env=BARIBIZ_GIT_SHA={}", git_short_sha());
    println!("cargo:rustc-env=BARIBIZ_BUILD_DATE={}", build_date());
}

fn git_short_sha() -> String {
    if let Ok(out) = Command::new("git").args(["rev-parse", "--short=7", "HEAD"]).output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() && s.is_ascii() {
                return s;
            }
        }
    }
    if let Ok(s) = std::env::var("GITHUB_SHA") {
        let s = s.trim();
        if s.len() >= 7 && s.is_ascii() {
            return s[..7].to_string();
        }
    }
    "unknown".to_string()
}

/// UTC date as `YYYY-MM-DD` (civil-from-days, no extra build dependency).
fn build_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}
