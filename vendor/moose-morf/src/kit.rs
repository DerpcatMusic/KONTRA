#![forbid(unsafe_code)]
//! Host helpers for plugin editors. Components, tokens, placement and meter ballistics live in
//! the `morf-kit` crates.

use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const COOLDOWN_MS: u64 = 1_000;
static EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_OPEN_MS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AllowedUrl {
    Http,
    OsDeepLink,
}

fn classify_url(url: &str) -> Option<AllowedUrl> {
    if url.is_empty()
        || url.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '`' | '\\' | '<' | '>')
        })
    {
        return None;
    }
    if url.starts_with("https://") || url.starts_with("http://") {
        Some(AllowedUrl::Http)
    } else if url.starts_with("x-apple.systempreferences:") || url.starts_with("musehub:") {
        Some(AllowedUrl::OsDeepLink)
    } else {
        None
    }
}

fn try_claim_cooldown(now_ms: u64, last_open_ms: &AtomicU64) -> bool {
    let mut prev = last_open_ms.load(Ordering::Relaxed);
    loop {
        if prev != 0 && now_ms.saturating_sub(prev) < COOLDOWN_MS {
            return false;
        }
        match last_open_ms.compare_exchange_weak(prev, now_ms, Ordering::AcqRel, Ordering::Relaxed)
        {
            Ok(_) => return true,
            Err(actual) => prev = actual,
        }
    }
}

fn monotonic_ms() -> u64 {
    let origin = EPOCH.get_or_init(Instant::now);
    // Offset by 1 so 0 remains the "never opened" sentinel.
    u64::try_from(origin.elapsed().as_millis())
        .unwrap_or(u64::MAX - 1)
        .saturating_add(1)
}

#[cfg(target_os = "macos")]
fn launch_os_deep_link(url: &str) {
    let _ = std::process::Command::new("open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(target_os = "windows")]
fn launch_os_deep_link(url: &str) {
    let _ = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn launch_os_deep_link(url: &str) {
    let _ = std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Opens `url` in the default browser (or an allowlisted OS deep link) on a detached worker
/// thread with a 1-second monotonic debounce so it never blocks the DAW UI thread.
///
/// Uses direct OS protocol handlers (`open`, `rundll32 url.dll,FileProtocolHandler`, `xdg-open`)
/// with a strict scheme/character allowlist, avoiding shell injection and Windows `cmd /C start`
/// `&` query truncation without adding external crate dependencies to `moose-morf`.
pub fn open_url(url: &str) {
    let Some(_kind) = classify_url(url) else {
        return;
    };
    if !try_claim_cooldown(monotonic_ms(), &LAST_OPEN_MS) {
        return;
    }
    let owned = url.to_owned();
    let _ = std::thread::Builder::new()
        .name("morf-open-url".into())
        .spawn(move || launch_os_deep_link(&owned));
}

/// Appends zero-PII plugin UTM query parameters (`utm_source`, `utm_medium=plugin`,
/// `utm_campaign`, `utm_content=vX.Y.Z_<tier>`) to `base_url`, stripping any pre-release or build
/// metadata from `pkg_version` and preserving any existing query string or fragment.
#[must_use]
pub fn append_plugin_utm(
    base_url: &str,
    source: &str,
    campaign: &str,
    pkg_version: &str,
    tier: &str,
) -> String {
    let core = pkg_version.split(['-', '+']).next().unwrap_or(pkg_version);
    let mut parts = core.split('.');
    let maj: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let min: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let pat: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let (without_frag, frag) = match base_url.split_once('#') {
        Some((base, f)) => (base, Some(f)),
        None => (base_url, None),
    };
    let sep = if without_frag.contains('?') { '&' } else { '?' };
    let mut url = String::with_capacity(without_frag.len() + 96);
    url.push_str(without_frag);
    let _ = write!(
        url,
        "{sep}utm_source={source}&utm_medium=plugin&utm_campaign={campaign}&utm_content=v{maj}.{min}.{pat}_{tier}"
    );
    if let Some(f) = frag {
        url.push('#');
        url.push_str(f);
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_allowed_and_blocked_urls() {
        assert_eq!(
            classify_url("https://matari-audio.com/morf?utm_source=morf&utm_medium=plugin"),
            Some(AllowedUrl::Http)
        );
        assert_eq!(
            classify_url(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            ),
            Some(AllowedUrl::OsDeepLink)
        );
        assert_eq!(classify_url("musehub://open"), Some(AllowedUrl::OsDeepLink));
        assert_eq!(classify_url("file:///etc/passwd"), None);
        assert_eq!(classify_url("javascript:alert(1)"), None);
        assert_eq!(
            classify_url("https://matari-audio.com/morf --proxy-server=evil"),
            None
        );
        assert_eq!(classify_url("https://matari-audio.com/morf\"&calc"), None);
        assert_eq!(classify_url("https://matari-audio.com/morf`id`"), None);
        assert_eq!(classify_url(""), None);
    }

    #[test]
    fn cooldown_blocks_rapid_double_clicks() {
        let state = AtomicU64::new(0);
        assert!(try_claim_cooldown(1, &state));
        assert!(!try_claim_cooldown(500, &state));
        assert!(!try_claim_cooldown(1_000, &state));
        assert!(try_claim_cooldown(1_001, &state));
    }

    #[test]
    fn appends_plugin_utm_cleanly() {
        assert_eq!(
            append_plugin_utm(
                "https://relay.matari-audio.com/room-42",
                "relay",
                "listen_page",
                "0.6.0-rc.1+abc",
                "free",
            ),
            "https://relay.matari-audio.com/room-42?utm_source=relay&utm_medium=plugin&utm_campaign=listen_page&utm_content=v0.6.0_free"
        );
        assert_eq!(
            append_plugin_utm(
                "https://relay.matari-audio.com/room-42?v=1#top",
                "relay",
                "listen_page",
                "0.6.0",
                "free",
            ),
            "https://relay.matari-audio.com/room-42?v=1&utm_source=relay&utm_medium=plugin&utm_campaign=listen_page&utm_content=v0.6.0_free#top"
        );
    }
}
