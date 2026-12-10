//! Cross-platform Native Access library access credential (`<JDX>` / `<HU>`) discovery.
//!
//! Legitimately purchased Kontakt libraries frequently omit `<JDX>` and `<HU>` from
//! their `.nicnt` files and instead store those user-installed access values in OS
//! registration stores populated by Native Access / Service Center:
//!
//! - **Windows**: Registry (`HKLM\SOFTWARE\Native Instruments\<RegKey>`,
//!   `HKLM\SOFTWARE\WOW6432Node\Native Instruments\<RegKey>`,
//!   `HKCU\SOFTWARE\Native Instruments\<RegKey>`) and Service Center XMLs
//!   (`%CommonProgramFiles%\Native Instruments\Service Center\*.xml`).
//! - **macOS**: Property lists (`/Library/Preferences/com.native-instruments.<RegKey>.plist`,
//!   `~/Library/Preferences/com.native-instruments.<RegKey>.plist`) and Service Center XMLs
//!   (`/Library/Application Support/Native Instruments/Service Center/*.xml`).
//! - **Linux (Wine / Bottles / Proton)**: `system.reg` / `user.reg` and
//!   `drive_c/Program Files*/Common Files/Native Instruments/Service Center/*.xml`
//!   inside discovered or caller-supplied Wine prefixes.
//!
//! This module only reads user-installed credentials from local files/stores and
//! never logs or hardcodes key material. Keystream expansion stays outside `ni-file`.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Maximum prefix of a `.nicnt` file scanned for `<ProductHints>` XML tags.
const NICNT_SCAN_BYTES: u64 = 256 * 1024;
/// Maximum ancestor directories walked when searching for a library `.nicnt` / `*_info.nkx`.
const MAX_ANCESTOR_DEPTH: usize = 16;

/// Decoded 32-byte `JDX` and 16-byte `HU` access values for an installed library.
///
/// Deliberately redacts key bytes in [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq)]
pub struct AccessCredentials {
    pub jdx: [u8; 32],
    pub hu: [u8; 16],
}

impl fmt::Debug for AccessCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessCredentials")
            .field("jdx", &"[redacted]")
            .field("hu", &"[redacted]")
            .finish()
    }
}

impl AccessCredentials {
    /// Parse hex-encoded 64-char `JDX` (32 bytes) and 32-char `HU` (16 bytes).
    pub fn from_hex(jdx_hex: &str, hu_hex: &str) -> Option<Self> {
        Some(Self {
            jdx: decode_hex_exact::<32>(jdx_hex.trim())?,
            hu: decode_hex_exact::<16>(hu_hex.trim())?,
        })
    }
}

/// Identifying metadata for a Kontakt library (extracted from `.nicnt`, `*_info.nkx`,
/// or OS registration records).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryIdentity {
    pub snpid: Option<String>,
    pub reg_key: Option<String>,
    pub name: Option<String>,
    pub content_dir: Option<PathBuf>,
}

/// One Native Instruments library record read from an OS registration store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredLibrary {
    pub identity: LibraryIdentity,
    pub credentials: Option<AccessCredentials>,
}

/// Explicit search locations for [`KeyStore::from_config`].
#[derive(Debug, Clone, Default)]
pub struct DiscoveryConfig {
    /// Extra directories containing Service Center `*.xml` files.
    pub service_center_dirs: Vec<PathBuf>,
    /// Extra directories containing `com.native-instruments.*.plist` files.
    pub plist_dirs: Vec<PathBuf>,
    /// Extra Wine / Bottles / Proton prefix roots (directories containing `system.reg`).
    pub wine_prefixes: Vec<PathBuf>,
    /// Extra standalone `.reg` files (Wine `system.reg` / `user.reg` format).
    pub reg_files: Vec<PathBuf>,
    /// Also query the current host OS's standard Native Access locations.
    pub query_os: bool,
}

/// In-memory index of registered Native Instruments libraries and their `JDX`/`HU` keys.
#[derive(Debug, Clone, Default)]
pub struct KeyStore {
    entries: Vec<RegisteredLibrary>,
}

impl KeyStore {
    /// Create an empty store (useful in tests or when populating manually).
    pub fn new() -> Self {
        Self::default()
    }

    /// Discover registered libraries from the host OS's standard Native Access locations.
    pub fn discover() -> Self {
        Self::from_config(&DiscoveryConfig {
            query_os: true,
            ..DiscoveryConfig::default()
        })
    }

    /// Discover registered libraries from explicit config paths (and optionally the host OS).
    pub fn from_config(config: &DiscoveryConfig) -> Self {
        let mut store = Self::new();
        for dir in &config.service_center_dirs {
            store.load_service_center_dir(dir);
        }
        for dir in &config.plist_dirs {
            store.load_plist_dir(dir);
        }
        for prefix in &config.wine_prefixes {
            store.load_wine_prefix(prefix);
        }
        for reg in &config.reg_files {
            store.load_reg_file(reg, None);
        }
        if config.query_os {
            store.load_os_defaults();
        }
        store
    }

    /// Add parsed entries directly.
    pub fn extend<I: IntoIterator<Item = RegisteredLibrary>>(&mut self, iter: I) {
        self.entries.extend(iter);
    }

    /// All discovered library records.
    pub fn entries(&self) -> &[RegisteredLibrary] {
        &self.entries
    }

    /// Find `JDX`/`HU` credentials matching `identity`.
    ///
    /// Match priority:
    /// 1. Exact case-insensitive `SNPID`
    /// 2. Exact case-insensitive `RegKey`
    /// 3. Exact case-insensitive `Name` (also cross-matched against `RegKey`)
    /// 4. Normalized `ContentDir` path equality
    pub fn find(&self, identity: &LibraryIdentity) -> Option<AccessCredentials> {
        // 1. SNPID match (strongest, unambiguous product id).
        if let Some(snpid) = identity.snpid.as_deref() {
            if let Some(creds) = self.entries.iter().find_map(|entry| {
                let creds = entry.credentials.as_ref()?;
                let candidate = entry.identity.snpid.as_deref()?;
                snpid_eq(snpid, candidate).then(|| creds.clone())
            }) {
                return Some(creds);
            }
        }

        // 2. RegKey match.
        if let Some(reg_key) = identity.reg_key.as_deref() {
            if let Some(creds) = self.entries.iter().find_map(|entry| {
                let creds = entry.credentials.as_ref()?;
                let matches = entry
                    .identity
                    .reg_key
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case(reg_key))
                    || entry
                        .identity
                        .name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(reg_key));
                matches.then(|| creds.clone())
            }) {
                return Some(creds);
            }
        }

        // 3. Name match (against either stored Name or RegKey).
        if let Some(name) = identity.name.as_deref() {
            if let Some(creds) = self.entries.iter().find_map(|entry| {
                let creds = entry.credentials.as_ref()?;
                let matches = entry
                    .identity
                    .name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
                    || entry
                        .identity
                        .reg_key
                        .as_deref()
                        .is_some_and(|k| k.eq_ignore_ascii_case(name));
                matches.then(|| creds.clone())
            }) {
                return Some(creds);
            }
        }

        // 4. ContentDir path match.
        if let Some(dir) = identity.content_dir.as_deref() {
            let target = normalize_dir_key(dir);
            if let Some(creds) = self.entries.iter().find_map(|entry| {
                let creds = entry.credentials.as_ref()?;
                let candidate = entry.identity.content_dir.as_deref()?;
                (normalize_dir_key(candidate) == target).then(|| creds.clone())
            }) {
                return Some(creds);
            }
        }

        None
    }

    /// Resolve `JDX`/`HU` credentials for a file inside a Kontakt library (e.g. `.nki`,
    /// `.nkm`, `.nkx`, `.nkr`, `.nksn`).
    ///
    /// Resolution order:
    /// 1. Embedded `<JDX>`/`<HU>` in an ancestor `.nicnt` (fast path).
    /// 2. `<SNPID>`/`<RegKey>`/`<Name>` + library folder from an ancestor `.nicnt`
    ///    (or `*_info.nkx`) looked up in `self`.
    /// 3. Ancestor directory matched directly against registered `ContentDir`s in `self`.
    pub fn resolve_for_path(&self, path: &Path) -> Option<AccessCredentials> {
        let abs = std::path::absolute(path).ok();
        let canon = path.canonicalize().ok();
        let candidates = [canon.as_deref(), abs.as_deref(), Some(path)];
        let mut identities = Vec::new();

        for candidate in candidates.into_iter().flatten() {
            if let Some((identity, embedded)) = inspect_ancestors(candidate) {
                if let Some(creds) = embedded {
                    return Some(creds);
                }
                identities.push(identity);
            }
        }

        for identity in &identities {
            if let Some(creds) = self.find(identity) {
                return Some(creds);
            }
        }

        // Fallback: match any ancestor directory directly against registered ContentDir.
        for candidate in candidates.into_iter().flatten() {
            for ancestor in candidate.ancestors().skip(1).take(MAX_ANCESTOR_DEPTH) {
                let probe = LibraryIdentity {
                    content_dir: Some(ancestor.to_path_buf()),
                    ..LibraryIdentity::default()
                };
                if let Some(creds) = self.find(&probe) {
                    return Some(creds);
                }
            }
        }

        None
    }

    /// Load all `*.xml` Service Center files from `dir`.
    pub fn load_service_center_dir(&mut self, dir: &Path) {
        for file in sorted_files(dir, |name| name.ends_with(".xml")) {
            if let Ok(bytes) = std::fs::read(&file) {
                let text = String::from_utf8_lossy(&bytes);
                self.entries.extend(parse_service_center_xml(&text));
            }
        }
    }

    /// Load all `com.native-instruments.*.plist` files from `dir`.
    pub fn load_plist_dir(&mut self, dir: &Path) {
        for file in sorted_files(dir, |name| {
            name.starts_with("com.native-instruments.") && name.ends_with(".plist")
        }) {
            let stem = file.file_stem().and_then(|s| s.to_str());
            if let Some(xml) = read_plist_as_xml(&file) {
                if let Some(entry) = parse_plist_xml(&xml, stem) {
                    self.entries.push(entry);
                }
            }
        }
    }

    /// Load Native Instruments registrations from a Wine / Bottles / Proton prefix.
    pub fn load_wine_prefix(&mut self, prefix: &Path) {
        for reg_name in ["system.reg", "user.reg"] {
            let reg_path = prefix.join(reg_name);
            if reg_path.is_file() {
                self.load_reg_file(&reg_path, Some(prefix));
            }
        }
        let drive_c = prefix.join("drive_c");
        for pf in ["Program Files", "Program Files (x86)"] {
            let sc = drive_c
                .join(pf)
                .join("Common Files")
                .join("Native Instruments")
                .join("Service Center");
            if sc.is_dir() {
                let before = self.entries.len();
                self.load_service_center_dir(&sc);
                for entry in &mut self.entries[before..] {
                    if let Some(dir) = entry.identity.content_dir.take() {
                        let raw = dir.to_string_lossy();
                        entry.identity.content_dir = Some(wine_host_path(prefix, &raw));
                    }
                }
            }
        }
    }

    /// Load Native Instruments keys from a single Wine `.reg` file.
    pub fn load_reg_file(&mut self, path: &Path, wine_prefix: Option<&Path>) {
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut parsed = parse_wine_reg(&text);
        if let Some(prefix) = wine_prefix {
            for entry in &mut parsed {
                if let Some(dir) = entry.identity.content_dir.take() {
                    let raw = dir.to_string_lossy();
                    entry.identity.content_dir = Some(wine_host_path(prefix, &raw));
                }
            }
        }
        self.entries.extend(parsed);
    }

    fn load_os_defaults(&mut self) {
        #[cfg(windows)]
        {
            for key in [
                r"HKLM\SOFTWARE\Native Instruments",
                r"HKLM\SOFTWARE\WOW6432Node\Native Instruments",
                r"HKCU\SOFTWARE\Native Instruments",
            ] {
                if let Some(text) = run_command("reg", &["query", key, "/s"]) {
                    self.entries.extend(parse_windows_reg_query(&text));
                }
            }
            for var in ["CommonProgramFiles", "CommonProgramFiles(x86)"] {
                if let Some(common) = std::env::var_os(var) {
                    let sc = PathBuf::from(common).join(r"Native Instruments\Service Center");
                    self.load_service_center_dir(&sc);
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            self.load_service_center_dir(Path::new(
                "/Library/Application Support/Native Instruments/Service Center",
            ));
            self.load_plist_dir(Path::new("/Library/Preferences"));
            if let Some(home) = home_dir() {
                self.load_plist_dir(&home.join("Library/Preferences"));
                self.load_service_center_dir(
                    &home.join("Library/Application Support/Native Instruments/Service Center"),
                );
            }
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if let Some(home) = home_dir() {
                for prefix in discover_wine_prefixes(&home) {
                    self.load_wine_prefix(&prefix);
                }
            }
        }
    }
}

/// Resolve `JDX`/`HU` credentials for `path`, checking embedded `.nicnt` keys first and
/// only querying OS stores (`KeyStore::discover`) when `.nicnt` omits them.
pub fn resolve_credentials_for_path(path: &Path) -> Option<AccessCredentials> {
    let abs = std::path::absolute(path).ok();
    let canon = path.canonicalize().ok();
    for candidate in [canon.as_deref(), abs.as_deref(), Some(path)]
        .into_iter()
        .flatten()
    {
        if let Some((_, Some(creds))) = inspect_ancestors(candidate) {
            return Some(creds);
        }
    }
    KeyStore::discover().resolve_for_path(path)
}

/// Read `<SNPID>`, `<RegKey>`, `<Name>`, and optional embedded `<JDX>`/`<HU>` from
/// a `.nicnt` (or `*_info.nkx` product XML) byte buffer.
pub fn parse_nicnt_metadata(bytes: &[u8]) -> (LibraryIdentity, Option<AccessCredentials>) {
    let snpid = xml_tag_bytes(bytes, b"SNPID");
    let reg_key = xml_tag_bytes(bytes, b"RegKey");
    let name = xml_tag_bytes(bytes, b"Name");
    let creds = xml_tag_bytes(bytes, b"JDX")
        .zip(xml_tag_bytes(bytes, b"HU"))
        .and_then(|(jdx, hu)| AccessCredentials::from_hex(&jdx, &hu));
    let identity = LibraryIdentity {
        snpid,
        reg_key,
        name,
        content_dir: None,
    };
    (identity, creds)
}

/// Parse one or more `<Product>` / `<ProductHints>` entries from a Service Center XML.
pub fn parse_service_center_xml(text: &str) -> Vec<RegisteredLibrary> {
    let mut blocks: Vec<&str> = Vec::new();
    // Multi-product XMLs (like NativeAccess.xml) wrap each entry in <Product>...</Product>.
    let mut rest = text;
    while let Some(start) = find_tag_start(rest, "<Product") {
        let after = &rest[start..];
        let Some(end) = after.find("</Product>") else {
            break;
        };
        let block = &after[..end + "</Product>".len()];
        blocks.push(block);
        rest = &after[end + "</Product>".len()..];
    }
    if blocks.is_empty() {
        blocks.push(text);
    }

    let mut out = Vec::new();
    for block in blocks {
        let snpid = xml_tag_str(block, "SNPID");
        let reg_key = xml_tag_str(block, "RegKey");
        let name = xml_tag_str(block, "Name");
        let content_dir = xml_tag_str(block, "ContentDir").map(PathBuf::from);
        let credentials = xml_tag_str(block, "JDX")
            .zip(xml_tag_str(block, "HU"))
            .and_then(|(jdx, hu)| AccessCredentials::from_hex(&jdx, &hu));
        if snpid.is_some()
            || reg_key.is_some()
            || name.is_some()
            || content_dir.is_some()
            || credentials.is_some()
        {
            out.push(RegisteredLibrary {
                identity: LibraryIdentity {
                    snpid,
                    reg_key,
                    name,
                    content_dir,
                },
                credentials,
            });
        }
    }
    out
}

/// Parse a macOS XML property list (`com.native-instruments.<RegKey>.plist`).
pub fn parse_plist_xml(text: &str, filename_stem: Option<&str>) -> Option<RegisteredLibrary> {
    let reg_key = filename_stem.and_then(|stem| {
        let lower = stem.to_ascii_lowercase();
        if lower.starts_with("com.native-instruments.") {
            let key = &stem["com.native-instruments.".len()..];
            (!key.is_empty()).then(|| key.to_owned())
        } else {
            (!stem.is_empty()).then(|| stem.to_owned())
        }
    });

    let snpid = plist_string_value(text, "SNPID");
    let name = plist_string_value(text, "Name");
    let content_dir = plist_string_value(text, "ContentDir").map(|raw| {
        macos_hfs_paths(&raw)
            .into_iter()
            .next()
            .unwrap_or_else(|| PathBuf::from(raw))
    });
    let credentials = plist_string_value(text, "JDX")
        .zip(plist_string_value(text, "HU"))
        .and_then(|(jdx, hu)| AccessCredentials::from_hex(&jdx, &hu));

    if snpid.is_none() && name.is_none() && content_dir.is_none() && credentials.is_none() {
        return None;
    }

    Some(RegisteredLibrary {
        identity: LibraryIdentity {
            snpid,
            reg_key,
            name,
            content_dir,
        },
        credentials,
    })
}

/// Parse Native Instruments library entries from a Wine `system.reg` / `user.reg` file.
pub fn parse_wine_reg(text: &str) -> Vec<RegisteredLibrary> {
    let mut out = Vec::new();
    let mut current_reg_key: Option<String> = None;
    let mut jdx: Option<String> = None;
    let mut hu: Option<String> = None;
    let mut snpid: Option<String> = None;
    let mut name: Option<String> = None;
    let mut content_dir: Option<PathBuf> = None;

    let flush = |out: &mut Vec<RegisteredLibrary>,
                 current_reg_key: &mut Option<String>,
                 jdx: &mut Option<String>,
                 hu: &mut Option<String>,
                 snpid: &mut Option<String>,
                 name: &mut Option<String>,
                 content_dir: &mut Option<PathBuf>| {
        let Some(reg_key) = current_reg_key.take() else {
            return;
        };
        let credentials = jdx
            .take()
            .zip(hu.take())
            .and_then(|(j, h)| AccessCredentials::from_hex(&j, &h));
        let snpid = snpid.take();
        let name = name.take();
        let content_dir = content_dir.take();
        if credentials.is_some() || snpid.is_some() || content_dir.is_some() || name.is_some() {
            out.push(RegisteredLibrary {
                identity: LibraryIdentity {
                    snpid,
                    reg_key: Some(reg_key),
                    name,
                    content_dir,
                },
                credentials,
            });
        }
    };

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            flush(
                &mut out,
                &mut current_reg_key,
                &mut jdx,
                &mut hu,
                &mut snpid,
                &mut name,
                &mut content_dir,
            );
            current_reg_key = extract_ni_reg_section(line);
            continue;
        }
        if current_reg_key.is_none() || line.is_empty() || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = parse_reg_kv_line(line) else {
            continue;
        };
        if key.eq_ignore_ascii_case("JDX") {
            jdx = Some(value);
        } else if key.eq_ignore_ascii_case("HU") {
            hu = Some(value);
        } else if key.eq_ignore_ascii_case("SNPID") {
            snpid = Some(value);
        } else if key.eq_ignore_ascii_case("Name") {
            name = Some(value);
        } else if key.eq_ignore_ascii_case("ContentDir") && !value.is_empty() {
            content_dir = Some(PathBuf::from(value));
        }
    }

    flush(
        &mut out,
        &mut current_reg_key,
        &mut jdx,
        &mut hu,
        &mut snpid,
        &mut name,
        &mut content_dir,
    );
    out
}

/// Parse Native Instruments entries from Windows `reg query ... /s` output.
pub fn parse_windows_reg_query(text: &str) -> Vec<RegisteredLibrary> {
    let mut out = Vec::new();
    let mut current_reg_key: Option<String> = None;
    let mut jdx: Option<String> = None;
    let mut hu: Option<String> = None;
    let mut snpid: Option<String> = None;
    let mut name: Option<String> = None;
    let mut content_dir: Option<PathBuf> = None;

    let flush = |out: &mut Vec<RegisteredLibrary>,
                 current_reg_key: &mut Option<String>,
                 jdx: &mut Option<String>,
                 hu: &mut Option<String>,
                 snpid: &mut Option<String>,
                 name: &mut Option<String>,
                 content_dir: &mut Option<PathBuf>| {
        let Some(reg_key) = current_reg_key.take() else {
            return;
        };
        let credentials = jdx
            .take()
            .zip(hu.take())
            .and_then(|(j, h)| AccessCredentials::from_hex(&j, &h));
        let snpid = snpid.take();
        let name = name.take();
        let content_dir = content_dir.take();
        if credentials.is_some() || snpid.is_some() || content_dir.is_some() || name.is_some() {
            out.push(RegisteredLibrary {
                identity: LibraryIdentity {
                    snpid,
                    reg_key: Some(reg_key),
                    name,
                    content_dir,
                },
                credentials,
            });
        }
    };

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !raw_line.starts_with(' ') && !raw_line.starts_with('\t') {
            flush(
                &mut out,
                &mut current_reg_key,
                &mut jdx,
                &mut hu,
                &mut snpid,
                &mut name,
                &mut content_dir,
            );
            current_reg_key = extract_ni_windows_key(trimmed);
            continue;
        }
        if current_reg_key.is_none() {
            continue;
        }
        let Some((key, value)) = parse_reg_query_value(trimmed) else {
            continue;
        };
        if key.eq_ignore_ascii_case("JDX") {
            jdx = Some(value);
        } else if key.eq_ignore_ascii_case("HU") {
            hu = Some(value);
        } else if key.eq_ignore_ascii_case("SNPID") {
            snpid = Some(value);
        } else if key.eq_ignore_ascii_case("Name") {
            name = Some(value);
        } else if key.eq_ignore_ascii_case("ContentDir") && !value.is_empty() {
            content_dir = Some(PathBuf::from(value));
        }
    }

    flush(
        &mut out,
        &mut current_reg_key,
        &mut jdx,
        &mut hu,
        &mut snpid,
        &mut name,
        &mut content_dir,
    );
    out
}

/// Convert a Windows path inside a Wine `prefix` to a host path.
pub fn wine_host_path(prefix: &Path, win: &str) -> PathBuf {
    let win = win.replace('\\', "/");
    let (drive, rest) = match win.as_bytes() {
        [d, b':', ..] if d.is_ascii_alphabetic() => (d.to_ascii_lowercase(), &win[2..]),
        _ => return PathBuf::from(win),
    };
    let rest = rest.trim_matches('/');
    let base = match drive {
        b'z' => PathBuf::from("/"),
        b'c' => prefix.join("drive_c"),
        d => prefix.join("dosdevices").join(format!("{}:", d as char)),
    };
    if rest.is_empty() {
        base
    } else {
        base.join(rest)
    }
}

/// Convert a macOS path written by NI (POSIX or colon-delimited HFS) to candidate host paths.
pub fn macos_hfs_paths(raw: &str) -> Vec<PathBuf> {
    if raw.starts_with('/') || !raw.contains(':') {
        return vec![PathBuf::from(raw)];
    }
    let mut parts = raw.split(':').filter(|p| !p.is_empty());
    let Some(volume) = parts.next() else {
        return Vec::new();
    };
    let rest: PathBuf = parts.collect();
    vec![
        Path::new("/Volumes").join(volume).join(&rest),
        Path::new("/").join(rest),
    ]
}

fn inspect_ancestors(path: &Path) -> Option<(LibraryIdentity, Option<AccessCredentials>)> {
    for parent in path.ancestors().skip(1).take(MAX_ANCESTOR_DEPTH) {
        let Ok(read_dir) = std::fs::read_dir(parent) else {
            continue;
        };
        let mut nicnts = Vec::new();
        let mut info_nkxs = Vec::new();
        for entry in read_dir.flatten() {
            let p = entry.path();
            if p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nicnt"))
            {
                nicnts.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with("_info.nkx"))
            {
                info_nkxs.push(p);
            }
        }
        nicnts.sort();
        info_nkxs.sort();

        let mut fallback: Option<LibraryIdentity> = None;
        for file in nicnts {
            let mut bytes = Vec::new();
            if File::open(&file)
                .and_then(|f| f.take(NICNT_SCAN_BYTES).read_to_end(&mut bytes))
                .is_err()
            {
                continue;
            }
            let (mut identity, creds) = parse_nicnt_metadata(&bytes);
            identity.content_dir = Some(parent.to_path_buf());
            if let Some(creds) = creds {
                return Some((identity, Some(creds)));
            }
            if fallback.is_none() {
                fallback = Some(identity);
            }
        }
        if let Some(identity) = fallback {
            return Some((identity, None));
        }

        // Older Kontakt 4/5 Player libraries ship `<Name>_info.nkx` containing product XML.
        for file in info_nkxs {
            if let Some((mut identity, creds)) = inspect_info_nkx(&file) {
                identity.content_dir = Some(parent.to_path_buf());
                return Some((identity, creds));
            }
        }
    }
    None
}

fn inspect_info_nkx(path: &Path) -> Option<(LibraryIdentity, Option<AccessCredentials>)> {
    let mut file = File::open(path).ok()?;
    let archive = crate::nkr::Archive::read_index(&mut file).ok()?;
    for entry in archive.members() {
        let lower = entry.name.to_ascii_lowercase();
        if lower.ends_with(".xml") || lower.ends_with(".nicnt") {
            if let Ok(bytes) = archive.read_entry(&mut file, &entry.name) {
                let (identity, creds) = parse_nicnt_metadata(&bytes);
                if identity.snpid.is_some()
                    || identity.reg_key.is_some()
                    || identity.name.is_some()
                    || creds.is_some()
                {
                    return Some((identity, creds));
                }
            }
        }
    }
    None
}

fn decode_hex_exact<const N: usize>(hex: &str) -> Option<[u8; N]> {
    let bytes = hex.as_bytes();
    if bytes.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (dest, pair) in out.iter_mut().zip(bytes.chunks_exact(2)) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        *dest = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn snpid_eq(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    // Compare zero-padded vs unpadded hex SNPIDs when both are hex (e.g. "014" vs "0014").
    let a_trim = a.trim_start_matches('0');
    let b_trim = b.trim_start_matches('0');
    !a_trim.is_empty() && a_trim.eq_ignore_ascii_case(b_trim)
}

fn normalize_dir_key(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    resolved
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn xml_tag_bytes(bytes: &[u8], tag: &[u8]) -> Option<String> {
    let open = [b"<", tag, b">"].concat();
    let close = [b"</", tag, b">"].concat();
    let start = bytes.windows(open.len()).position(|w| w == open)? + open.len();
    let rest = bytes.get(start..)?;
    let end = rest.windows(close.len()).position(|w| w == close)?;
    let text = std::str::from_utf8(rest.get(..end)?.trim_ascii()).ok()?;
    let unescaped = unescape_xml(text);
    (!unescaped.is_empty()).then_some(unescaped)
}

fn xml_tag_str(text: &str, tag: &str) -> Option<String> {
    xml_tag_bytes(text.as_bytes(), tag.as_bytes())
}

fn find_tag_start(haystack: &str, prefix: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(rel) = haystack[offset..].find(prefix) {
        let pos = offset + rel;
        let next = haystack.as_bytes().get(pos + prefix.len()).copied();
        if matches!(next, Some(b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/')) {
            return Some(pos);
        }
        offset = pos + prefix.len();
    }
    None
}

fn plist_string_value(text: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let start = text.find(&needle)? + needle.len();
    let rest = text.get(start..)?.trim_start();
    let after_open = rest.strip_prefix("<string>")?;
    let (value, _) = after_open.split_once("</string>")?;
    let unescaped = unescape_xml(value.trim());
    (!unescaped.is_empty()).then_some(unescaped)
}

fn extract_ni_reg_section(line: &str) -> Option<String> {
    let inner = line.strip_prefix('[')?.split(']').next()?;
    let normalized = inner.replace("\\\\", "\\");
    extract_ni_subkey(&normalized)
}

fn extract_ni_windows_key(line: &str) -> Option<String> {
    extract_ni_subkey(line)
}

fn extract_ni_subkey(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let marker = "native instruments\\";
    let pos = lower.find(marker)? + marker.len();
    let rest = path.get(pos..)?.trim_matches('\\');
    if rest.is_empty() || rest.contains('\\') {
        return None;
    }
    Some(rest.to_owned())
}

fn parse_reg_kv_line(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('"')?;
    let (key, rhs) = rest.split_once("\"=\"")?;
    let raw_val = rhs.strip_suffix('"')?;
    let value = unescape_reg_string(raw_val);
    Some((key.to_owned(), value))
}

fn parse_reg_query_value(line: &str) -> Option<(String, String)> {
    // Format: `<ValueName>    REG_SZ    <ValueData>`
    let (name_part, rest) = line.split_once("REG_SZ")?;
    let key = name_part.trim();
    let val = rest.trim();
    if key.is_empty() {
        return None;
    }
    Some((key.to_owned(), val.to_owned()))
}

fn unescape_reg_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn unescape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                num if num.starts_with("#x") || num.starts_with("#X") => {
                    u32::from_str_radix(&num[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                num if num.starts_with('#') => {
                    num[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &rest[semi + 1..];
                continue;
            }
        }
        out.push('&');
    }
    out.push_str(rest);
    out
}

fn sorted_files(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| keep(&entry.file_name().to_string_lossy().to_ascii_lowercase()))
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn read_plist_as_xml(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.starts_with(b"bplist") {
        #[cfg(target_os = "macos")]
        {
            let p = path.to_string_lossy().into_owned();
            return run_command("plutil", &["-convert", "xml1", "-o", "-", &p]);
        }
        #[cfg(not(target_os = "macos"))]
        {
            return None;
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(any(windows, target_os = "macos"))]
fn run_command(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(unix)]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn discover_wine_prefixes(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("WINEPREFIX")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    out.push(home.join(".wine"));
    for parent in [
        ".local/share/wineprefixes",
        ".local/share/bottles/bottles",
        ".var/app/com.usebottles.bottles/data/bottles/bottles",
        "Games",
    ] {
        for dir in child_dirs(&home.join(parent)) {
            out.push(dir.join("prefix"));
            out.push(dir);
        }
    }
    for compat in [
        ".steam/steam/steamapps/compatdata",
        ".local/share/Steam/steamapps/compatdata",
    ] {
        for dir in child_dirs(&home.join(compat)) {
            out.push(dir.join("pfx"));
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|p| p.join("system.reg").is_file() && seen.insert(p.clone()));
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("nifile-access-{label}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn credentials_debug_redacts_key_material() {
        let creds = AccessCredentials {
            jdx: [0xAB; 32],
            hu: [0xCD; 16],
        };
        let rendered = format!("{creds:?}");
        assert!(rendered.contains("redacted"));
        assert!(!rendered.contains("ab") && !rendered.contains("AB") && !rendered.contains("171"));
    }

    #[test]
    fn resolves_keys_from_service_center_xml_when_nicnt_omits_them() {
        let root = temp_dir("service-center");
        let lib_dir = root.join("Libraries/Example Strings");
        let patch = lib_dir.join("Instruments/Lead.nki");
        let sc_dir = root.join("Service Center");
        std::fs::create_dir_all(patch.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&sc_dir).unwrap();
        std::fs::write(&patch, b"").unwrap();
        // Real purchased .nicnt without <JDX>/<HU>.
        std::fs::write(
            lib_dir.join("Example Strings.nicnt"),
            b"<ProductHints><Product><Name>Example &amp; Strings</Name><RegKey>Example Strings</RegKey><SNPID>1fc</SNPID></Product></ProductHints>",
        )
        .unwrap();

        let jdx_hex = "0123456789abcdef".repeat(4);
        let hu_hex = "fedcba9876543210".repeat(2);
        std::fs::write(
            sc_dir.join("Example Strings.xml"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<ProductHints>
  <Product>
    <Name>Example &amp; Strings</Name>
    <RegKey>Example Strings</RegKey>
    <SNPID>1FC</SNPID>
    <JDX>{jdx_hex}</JDX>
    <HU>{hu_hex}</HU>
  </Product>
</ProductHints>"#
            ),
        )
        .unwrap();

        let store = KeyStore::from_config(&DiscoveryConfig {
            service_center_dirs: vec![sc_dir],
            query_os: false,
            ..DiscoveryConfig::default()
        });
        let creds = store
            .resolve_for_path(&patch)
            .expect("should resolve JDX/HU from Service Center XML");
        assert_eq!(
            creds,
            AccessCredentials::from_hex(&jdx_hex, &hu_hex).unwrap()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_keys_from_macos_plist_when_nicnt_omits_them() {
        let root = temp_dir("macos-plist");
        let lib_dir = root.join("Libraries/Studio Brass");
        let patch = lib_dir.join("Instruments/Horn.nki");
        let plist_dir = root.join("Preferences");
        std::fs::create_dir_all(patch.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&plist_dir).unwrap();
        std::fs::write(&patch, b"").unwrap();
        std::fs::write(
            lib_dir.join("Studio Brass.nicnt"),
            b"<ProductHints><Name>Studio Brass</Name><RegKey>Studio Brass</RegKey><SNPID>7a4</SNPID></ProductHints>",
        )
        .unwrap();

        let jdx_hex = "aa".repeat(32);
        let hu_hex = "55".repeat(16);
        std::fs::write(
            plist_dir.join("com.native-instruments.Studio Brass.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>ContentDir</key>
    <string>Macintosh HD:Users:Shared:Studio Brass:</string>
    <key>HU</key>
    <string>{hu_hex}</string>
    <key>JDX</key>
    <string>{jdx_hex}</string>
</dict>
</plist>"#
            ),
        )
        .unwrap();

        let store = KeyStore::from_config(&DiscoveryConfig {
            plist_dirs: vec![plist_dir],
            query_os: false,
            ..DiscoveryConfig::default()
        });
        let creds = store
            .resolve_for_path(&patch)
            .expect("should resolve JDX/HU from macOS plist by RegKey");
        assert_eq!(creds.jdx, [0xAA; 32]);
        assert_eq!(creds.hu, [0x55; 16]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_keys_from_wine_system_reg_when_nicnt_omits_them() {
        let root = temp_dir("wine-reg");
        let lib_dir = root.join("Libraries/Nordic Piano");
        let patch = lib_dir.join("Instruments/Grand.nki");
        let prefix = root.join("wineprefix");
        std::fs::create_dir_all(patch.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&prefix).unwrap();
        std::fs::write(&patch, b"").unwrap();
        std::fs::write(
            lib_dir.join("Nordic Piano.nicnt"),
            b"<ProductHints><Name>Nordic Piano</Name><RegKey>Nordic Piano</RegKey><SNPID>c09</SNPID></ProductHints>",
        )
        .unwrap();

        let jdx_hex = "1122334455667788".repeat(4);
        let hu_hex = "99aabbccddeeff00".repeat(2);
        let win_dir = format!("Z:{}", lib_dir.to_string_lossy().replace('/', "\\\\"));
        std::fs::write(
            prefix.join("system.reg"),
            format!(
                r#"WINE REGISTRY Version 2
;; All keys relative to \\Machine

[Software\\Native Instruments\\Nordic Piano] 1700000000
"ContentDir"="{win_dir}"
"HU"="{hu_hex}"
"JDX"="{jdx_hex}"
"Visibility"=dword:00000003
"#
            ),
        )
        .unwrap();

        let store = KeyStore::from_config(&DiscoveryConfig {
            wine_prefixes: vec![prefix],
            query_os: false,
            ..DiscoveryConfig::default()
        });
        let creds = store
            .resolve_for_path(&patch)
            .expect("should resolve JDX/HU from Wine system.reg");
        assert_eq!(
            creds,
            AccessCredentials::from_hex(&jdx_hex, &hu_hex).unwrap()
        );

        // Also verifies ContentDir fallback works even if .nicnt is removed.
        std::fs::remove_file(lib_dir.join("Nordic Piano.nicnt")).unwrap();
        let creds_by_dir = store
            .resolve_for_path(&patch)
            .expect("should resolve JDX/HU via Wine ContentDir fallback");
        assert_eq!(creds_by_dir, creds);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_windows_reg_query_output_and_embedded_nicnt_takes_priority() {
        let jdx_os = "22".repeat(32);
        let hu_os = "33".repeat(16);
        let query = format!(
            "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Native Instruments\\Concert Harp\r\n    ContentDir    REG_SZ    D:\\Libraries\\Concert Harp\\\r\n    JDX    REG_SZ    {jdx_os}\r\n    HU    REG_SZ    {hu_os}\r\n    SNPID    REG_SZ    b12\r\n"
        );
        let entries = parse_windows_reg_query(&query);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].identity.reg_key.as_deref(), Some("Concert Harp"));
        assert_eq!(entries[0].identity.snpid.as_deref(), Some("b12"));
        assert_eq!(
            entries[0].credentials.as_ref().unwrap(),
            &AccessCredentials {
                jdx: [0x22; 32],
                hu: [0x33; 16],
            }
        );

        let root = temp_dir("embedded-priority");
        let lib_dir = root.join("Concert Harp");
        let patch = lib_dir.join("Harp.nki");
        std::fs::create_dir_all(&lib_dir).unwrap();
        std::fs::write(&patch, b"").unwrap();
        let jdx_emb = "77".repeat(32);
        let hu_emb = "88".repeat(16);
        std::fs::write(
            lib_dir.join("Concert Harp.nicnt"),
            format!(
                "<ProductHints><SNPID>b12</SNPID><JDX>{jdx_emb}</JDX><HU>{hu_emb}</HU></ProductHints>"
            ),
        )
        .unwrap();
        let mut store = KeyStore::new();
        store.extend(entries);
        let resolved = store.resolve_for_path(&patch).unwrap();
        assert_eq!(resolved.jdx, [0x77; 32]);
        assert_eq!(resolved.hu, [0x88; 16]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
