use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// Cap for sequential filename numbering before switching to millisecond timestamps
const MAX_FILENAME_INDEX: u32 = 999;
const IO_RETRY_LIMIT: u32 = 3;

/// Returns `true` if `path` resides inside `output_dir` or matches the SQLite cache DB
/// (including `-wal`, `-shm`, or `-journal` sidecars).
pub fn should_skip_entry(path: &Path, output_dir: Option<&Path>, cache_db: Option<&Path>) -> bool {
    if output_dir.is_some_and(|out| path.starts_with(out)) {
        return true;
    }
    let Some(db) = cache_db else {
        return false;
    };
    if path == db {
        return true;
    }
    let db_str = db.as_os_str().to_string_lossy();
    let path_str = path.as_os_str().to_string_lossy();
    path_str.starts_with(db_str.as_ref())
        && matches!(&path_str[db_str.len()..], "-wal" | "-shm" | "-journal")
}

/// Formats a byte count into a human-readable string (B, KB, MB, GB, TB).
pub fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;
    const TB: u64 = 1024 * 1024 * 1024 * 1024;

    if bytes >= TB {
        format!("{:.2} TB", bytes as f64 / TB as f64)
    } else if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.2} KB", bytes as f64 / KB as f64)
    } else {
        format!("{} B", bytes)
    }
}

/// Generates a collision-safe output path (`<base>_<suffix>_1.<ext>` .. `_999.<ext>`),
/// falling back to a Unix millisecond timestamp if all 999 slots are occupied.
pub fn get_unique_filename(
    output_dir: Option<&Path>,
    dir_name: &str,
    base_suffix: &str,
    extension: &str,
) -> PathBuf {
    let sanitized_dir = dir_name
        .replace(['?', '*', ':', '"', '<', '>', '|', '\\', '/'], "_")
        // Windows forbids trailing spaces and periods in file/folder names
        .trim_end_matches([' ', '.'])
        .to_string();

    let fallback_dir = if sanitized_dir.is_empty() {
        "output"
    } else {
        sanitized_dir.as_str()
    };

    let base_name = if is_windows_reserved_name(fallback_dir) {
        format!("{}_safe", fallback_dir)
    } else {
        fallback_dir.to_string()
    };

    let base_path = output_dir.unwrap_or_else(|| Path::new(""));
    let clean_ext = extension.trim_start_matches('.');

    for index in 1..=MAX_FILENAME_INDEX {
        let filename = format!("{}_{}_{}.{}", base_name, base_suffix, index, clean_ext);
        let path = base_path.join(&filename);

        if !entry_exists_resilient(&path) {
            return path;
        }
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    base_path.join(format!(
        "{}_{}_{}.{}",
        base_name, base_suffix, ts, clean_ext
    ))
}

/// Checks if a path entry exists (including broken symlinks) with brief retries
/// for temporary antivirus locks.
fn entry_exists_resilient(path: &Path) -> bool {
    for attempt in 0..IO_RETRY_LIMIT {
        match fs::symlink_metadata(path) {
            Ok(_) => return true,
            Err(e) if e.kind() == ErrorKind::NotFound => return false,
            Err(e) if e.kind() == ErrorKind::PermissionDenied => return true,
            Err(_) => {
                if attempt + 1 < IO_RETRY_LIMIT {
                    thread::sleep(Duration::from_millis(200 * (attempt as u64 + 1)));
                }
            }
        }
    }
    true
}

/// Zero-allocation check for Windows reserved DOS device names (`CON`, `COM1`–`COM9`, etc.).
fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);

    if stem.eq_ignore_ascii_case("CON")
        || stem.eq_ignore_ascii_case("PRN")
        || stem.eq_ignore_ascii_case("AUX")
        || stem.eq_ignore_ascii_case("NUL")
        || stem.eq_ignore_ascii_case("CLOCK$")
    {
        return true;
    }

    let bytes = stem.as_bytes();
    bytes.len() == 4
        && (bytes[..3].eq_ignore_ascii_case(b"COM") || bytes[..3].eq_ignore_ascii_case(b"LPT"))
        && matches!(bytes[3], b'1'..=b'9')
}
