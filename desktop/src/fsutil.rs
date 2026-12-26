//! Small file helpers shared by the license mirror, the activation file and the backups.
use std::io::Write;
use std::path::{Path, PathBuf};

/// `<path>.tmp` next to the target (same folder, so the final rename never crosses a volume).
fn temp_sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Writes `bytes` so that a power cut leaves either the old file or the complete new one, never a torn file:
/// temp file in the same folder, flushed to disk (fsync), then renamed over the target.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = temp_sibling(path);
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Flushes an existing file to disk (used for backup copies before they are renamed into place).
pub fn sync_file(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().read(true).write(true).open(path)?.sync_all()
}

#[cfg(test)]
pub(crate) fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("baribiz-test-{tag}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("test dir");
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_creates_and_replaces_without_leaving_a_temp_file() {
        let dir = test_dir("atomic");
        let target = dir.join("license.dat");
        atomic_write(&target, b"t=one\n").expect("first write");
        assert_eq!(std::fs::read(&target).expect("read"), b"t=one\n");
        atomic_write(&target, b"t=two-and-longer\n").expect("second write");
        assert_eq!(std::fs::read(&target).expect("read"), b"t=two-and-longer\n");
        atomic_write(&target, b"x").expect("shorter write");
        assert_eq!(std::fs::read(&target).expect("read"), b"x", "no tail of the longer old content");
        assert!(!temp_sibling(&target).exists(), "temp file must be renamed away");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_into_a_missing_folder_fails_cleanly() {
        let dir = test_dir("atomic-missing");
        let target = dir.join("no-such-subfolder").join("f.dat");
        assert!(atomic_write(&target, b"x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
