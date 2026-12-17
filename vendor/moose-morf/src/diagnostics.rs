#![forbid(unsafe_code)]
//! Rotating structured diagnostics logger and OS-standard data paths for `moose-morf`.
//!
//! Uses only standard OS application data directories (`%LOCALAPPDATA%` on Windows,
//! `~/Library/Logs` & `~/Library/Caches` on macOS, XDG state/cache on Linux) with
//! bounded file rotation (`MAX_LOG_BYTES` x `MAX_ROTATED_FILES`). Never called from
//! audio threads.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const APP_DIR_NAME: &str = "MatariAudio";
const LOG_FILE_NAME: &str = "morf-editor.jsonl";
/// Maximum size of the active diagnostics log before rotation (512 KiB).
pub(crate) const MAX_LOG_BYTES: u64 = 512 * 1024;
/// Number of rotated backup log files kept alongside the active file.
pub(crate) const MAX_ROTATED_FILES: usize = 3;

static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Whether `MORF_FORCE_CPU` is enabled in the environment (`!= ""` and `!= "0"`).
#[must_use]
pub fn gpu_forced_cpu() -> bool {
    parse_truthy_env(std::env::var_os("MORF_FORCE_CPU").as_deref())
}

pub(crate) fn parse_truthy_env(value: Option<&std::ffi::OsStr>) -> bool {
    let Some(raw) = value else { return false };
    let Some(s) = raw.to_str() else {
        return !raw.is_empty();
    };
    let trimmed = s.trim();
    !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("0")
        && !trimmed.eq_ignore_ascii_case("false")
        && !trimmed.eq_ignore_ascii_case("no")
        && !trimmed.eq_ignore_ascii_case("off")
}

/// Standard OS directory for structured rotating editor diagnostics logs.
#[must_use]
pub fn diagnostics_log_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("MORF_DIAGNOSTICS_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(override_dir).join("logs");
    }
    default_log_dir()
}

/// Standard OS directory for per-driver GPU crash sentinel markers.
#[must_use]
pub fn sentinel_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("MORF_DIAGNOSTICS_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(override_dir).join("sentinel");
    }
    default_sentinel_dir()
}

fn default_log_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(local).join(APP_DIR_NAME).join("logs");
        }
        std::env::temp_dir().join(APP_DIR_NAME).join("logs")
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Logs")
                .join(APP_DIR_NAME);
        }
        std::env::temp_dir().join(APP_DIR_NAME).join("logs")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(state).join(APP_DIR_NAME).join("logs");
        }
        if let Some(cache) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(cache).join(APP_DIR_NAME).join("logs");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("state")
                .join(APP_DIR_NAME)
                .join("logs");
        }
        std::env::temp_dir().join(APP_DIR_NAME).join("logs")
    }
}

fn default_sentinel_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(local).join(APP_DIR_NAME).join("sentinel");
        }
        std::env::temp_dir().join(APP_DIR_NAME).join("sentinel")
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Caches")
                .join(APP_DIR_NAME)
                .join("sentinel");
        }
        std::env::temp_dir().join(APP_DIR_NAME).join("sentinel")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(state).join(APP_DIR_NAME).join("sentinel");
        }
        if let Some(cache) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(cache).join(APP_DIR_NAME).join("sentinel");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("state")
                .join(APP_DIR_NAME)
                .join("sentinel");
        }
        std::env::temp_dir().join(APP_DIR_NAME).join("sentinel")
    }
}

/// Appends one structured JSONL event to the rotating diagnostics log (best-effort, never panics).
pub(crate) fn log_event(level: &str, event: &str, detail: &str) {
    let dir = diagnostics_log_dir();
    let _ = append_event_in(&dir, level, event, detail, MAX_LOG_BYTES, MAX_ROTATED_FILES);
}

pub(crate) fn append_event_in(
    dir: &Path,
    level: &str,
    event: &str,
    detail: &str,
    max_bytes: u64,
    max_rotated: usize,
) -> std::io::Result<()> {
    let _guard = LOG_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fs::create_dir_all(dir)?;
    let path = dir.join(LOG_FILE_NAME);
    if max_bytes > 0
        && let Ok(meta) = fs::metadata(&path)
        && meta.len() >= max_bytes
    {
        rotate_files(&path, max_rotated);
    }
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let pid = std::process::id();
    let mut line = String::with_capacity(96 + event.len() + detail.len());
    line.push_str("{\"ts_ms\":");
    line.push_str(&ts_ms.to_string());
    line.push_str(",\"pid\":");
    line.push_str(&pid.to_string());
    line.push_str(",\"os\":\"");
    push_json_escaped(&mut line, std::env::consts::OS);
    line.push_str("\",\"level\":\"");
    push_json_escaped(&mut line, level);
    line.push_str("\",\"event\":\"");
    push_json_escaped(&mut line, event);
    line.push_str("\",\"detail\":\"");
    push_json_escaped(&mut line, detail);
    line.push_str("\"}\n");

    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(line.as_bytes())
}

fn rotate_files(base: &Path, max_rotated: usize) {
    if max_rotated == 0 {
        let _ = fs::remove_file(base);
        return;
    }
    let oldest = rotated_path(base, max_rotated);
    let _ = fs::remove_file(&oldest);
    for idx in (1..max_rotated).rev() {
        let src = rotated_path(base, idx);
        let dst = rotated_path(base, idx + 1);
        if src.exists() {
            let _ = fs::rename(&src, &dst);
        }
    }
    if base.exists() {
        let _ = fs::rename(base, rotated_path(base, 1));
    }
}

fn rotated_path(base: &Path, index: usize) -> PathBuf {
    let mut s = base.as_os_str().to_os_string();
    s.push(format!(".{index}"));
    PathBuf::from(s)
}

fn push_json_escaped(out: &mut String, input: &str) {
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn parse_truthy_env_handles_empty_zero_and_enabled_values() {
        assert!(!parse_truthy_env(None));
        assert!(!parse_truthy_env(Some(OsStr::new(""))));
        assert!(!parse_truthy_env(Some(OsStr::new("0"))));
        assert!(parse_truthy_env(Some(OsStr::new("1"))));
        assert!(parse_truthy_env(Some(OsStr::new("true"))));
    }

    #[test]
    fn rotating_diagnostics_log_writes_escaped_jsonl_and_rotates_bounded() {
        let dir = std::env::temp_dir().join(format!("morf_diag_rot_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for i in 0..8 {
            append_event_in(
                &dir,
                "warn",
                "gpu.fallback",
                &format!("line \"#{i}\"\nnext"),
                120,
                2,
            )
            .expect("append diagnostics event");
        }
        let active = fs::read_to_string(dir.join(LOG_FILE_NAME)).expect("read active log");
        assert!(active.contains("\"event\":\"gpu.fallback\""));
        assert!(active.contains("\\\"#7\\\"\\nnext"));
        assert!(
            dir.join(format!("{LOG_FILE_NAME}.1")).exists(),
            "first rotated backup must exist"
        );
        assert!(
            dir.join(format!("{LOG_FILE_NAME}.2")).exists(),
            "second rotated backup must exist"
        );
        assert!(
            !dir.join(format!("{LOG_FILE_NAME}.3")).exists(),
            "rotation must stay bounded to max_rotated"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
