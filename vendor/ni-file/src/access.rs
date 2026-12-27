//! Cross-platform Native Access library access credential (`<JDX>` / `<HU>`) and
//! `ContentDir` discovery.
//!
//! Legitimately purchased Kontakt libraries frequently omit `<JDX>` and `<HU>` from
//! their `.nicnt` files and instead store those user-installed access values and
//! content paths in OS registration stores populated by Native Access / Service Center:
//!
//! - **Windows**: Registry (`HKLM\SOFTWARE\Native Instruments\<RegKey>`,
//!   `HKLM\SOFTWARE\WOW6432Node\Native Instruments\<RegKey>`,
//!   `HKCU\SOFTWARE\Native Instruments\<RegKey>`), Native Access 2 JSON records
//!   (`%PUBLIC%\Documents\Native Instruments\installed_products\*.json`), and Service
//!   Center XMLs (`%CommonProgramFiles%\Native Instruments\Service Center\*.xml`).
//! - **macOS**: Property lists (`/Library/Preferences/com.native-instruments.<RegKey>.plist`,
//!   `~/Library/Preferences/com.native-instruments.<RegKey>.plist`), Native Access 2 JSON
//!   records (`/Users/Shared/Native Instruments/installed_products/*.json`), and Service
//!   Center XMLs (`/Library/Application Support/Native Instruments/Service Center/*.xml`).
//! - **Linux (Wine / Bottles / Proton)**: `system.reg` / `user.reg`,
//!   `drive_c/users/Public/Documents/Native Instruments/installed_products/*.json`, and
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
use std::sync::OnceLock;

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
    /// Extra directories containing Native Access 2 `installed_products/*.json` files.
    pub installed_products_dirs: Vec<PathBuf>,
    /// Extra Wine / Bottles / Proton prefix roots (directories containing `system.reg` or `drive_c`).
    pub wine_prefixes: Vec<PathBuf>,
    /// Extra standalone `.reg` files (Wine `system.reg` / `user.reg` format).
    pub reg_files: Vec<PathBuf>,
    /// Also query the current host OS's standard Native Access locations.
    pub query_os: bool,
}

impl DiscoveryConfig {
    /// Classify caller-supplied `roots` into Service Center, `.plist`, Native Access 2
    /// `installed_products`, Wine prefix, and standalone `.reg` paths.
    pub fn from_roots(roots: &[PathBuf], query_os: bool) -> Self {
        let mut config = Self {
            query_os,
            ..Self::default()
        };
        for root in roots {
            if root.is_file() {
                if root
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("reg"))
                {
                    config.reg_files.push(root.clone());
                }
                continue;
            }
            if !root.is_dir() {
                continue;
            }
            if root.join("system.reg").is_file()
                || root.join("user.reg").is_file()
                || root.join("drive_c").is_dir()
            {
                config.wine_prefixes.push(root.clone());
            }
            let sc = root.join("Service Center");
            if sc.is_dir() {
                config.service_center_dirs.push(sc);
            }
            if root
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("installed_products"))
            {
                config.installed_products_dirs.push(root.clone());
            }
            for rel in [
                Path::new("installed_products"),
                Path::new("Native Instruments/installed_products"),
                Path::new("Documents/Native Instruments/installed_products"),
                Path::new("Users/Shared/Native Instruments/installed_products"),
            ] {
                let candidate = root.join(rel);
                if candidate.is_dir() {
                    config.installed_products_dirs.push(candidate);
                }
            }
            for ip in wine_installed_products_dirs(root) {
                config.installed_products_dirs.push(ip);
            }
            for sc in wine_service_center_dirs(root) {
                config.service_center_dirs.push(sc);
            }
            let mac_sc = root.join("Library/Application Support/Native Instruments/Service Center");
            if mac_sc.is_dir() {
                config.service_center_dirs.push(mac_sc);
            }
            let mac_prefs = root.join("Library/Preferences");
            if mac_prefs.is_dir() {
                config.plist_dirs.push(mac_prefs);
            }
            config.service_center_dirs.push(root.clone());
            config.plist_dirs.push(root.clone());
        }
        config
    }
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

    /// Discover registered libraries from caller-supplied `roots` plus host OS locations.
    pub fn discover_with_roots(roots: &[PathBuf]) -> Self {
        Self::from_config(&DiscoveryConfig::from_roots(roots, true))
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
        for dir in &config.installed_products_dirs {
            store.load_installed_products_dir(dir);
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
        store.enrich_and_link_entries();
        store
    }

    /// Add parsed entries directly.
    pub fn extend<I: IntoIterator<Item = RegisteredLibrary>>(&mut self, iter: I) {
        self.entries.extend(iter);
        self.enrich_and_link_entries();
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
                self.entries.extend(parse_plist_xml(&xml, stem));
            }
        }
    }

    /// Load all Native Access 2 `installed_products/*.json` records from `dir`.
    pub fn load_installed_products_dir(&mut self, dir: &Path) {
        self.load_installed_products_dir_inner(dir, None);
    }

    fn load_installed_products_dir_inner(&mut self, dir: &Path, wine_prefix: Option<&Path>) {
        for file in sorted_files(dir, |name| name.ends_with(".json")) {
            let Ok(bytes) = std::fs::read(&file) else {
                continue;
            };
            let stem = file.file_stem().and_then(|s| s.to_str());
            let text = String::from_utf8_lossy(&bytes);
            let mut parsed = parse_installed_product_json(&text, stem);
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
        for sc in wine_service_center_dirs(&drive_c) {
            let before = self.entries.len();
            self.load_service_center_dir(&sc);
            for entry in &mut self.entries[before..] {
                if let Some(dir) = entry.identity.content_dir.take() {
                    let raw = dir.to_string_lossy();
                    entry.identity.content_dir = Some(wine_host_path(prefix, &raw));
                }
            }
        }
        let mut seen_ip = BTreeSet::new();
        for dir in wine_installed_products_dirs(&drive_c) {
            let key = normalize_dir_key(&dir);
            if seen_ip.insert(key) {
                self.load_installed_products_dir_inner(&dir, Some(prefix));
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

    /// Scan `.nicnt` / `*_info.nkx` files inside discovered `ContentDir`s and cross-link
    /// `SNPID`, `ContentDir`, and `AccessCredentials` across matching registration records.
    fn enrich_and_link_entries(&mut self) {
        let mut companion_entries = Vec::new();
        for entry in &mut self.entries {
            let Some(dir) = entry.identity.content_dir.clone() else {
                continue;
            };
            if !dir.is_dir() {
                continue;
            }
            if let Some((nicnt_id, nicnt_creds)) = inspect_library_dir(&dir) {
                if entry.identity.snpid.is_none() {
                    entry.identity.snpid = nicnt_id.snpid.clone();
                }
                if entry.identity.reg_key.is_none() {
                    entry.identity.reg_key = nicnt_id.reg_key.clone();
                }
                if entry.identity.name.is_none() {
                    entry.identity.name = nicnt_id.name.clone();
                }
                if entry.credentials.is_none() {
                    entry.credentials = nicnt_creds.clone();
                }
                let distinct_name = nicnt_id.name.as_deref().is_some_and(|n| {
                    entry
                        .identity
                        .name
                        .as_deref()
                        .is_some_and(|en| !en.eq_ignore_ascii_case(n))
                });
                let distinct_reg = nicnt_id.reg_key.as_deref().is_some_and(|r| {
                    entry
                        .identity
                        .reg_key
                        .as_deref()
                        .is_some_and(|er| !er.eq_ignore_ascii_case(r))
                });
                if distinct_name || distinct_reg {
                    companion_entries.push(RegisteredLibrary {
                        identity: LibraryIdentity {
                            content_dir: Some(dir),
                            ..nicnt_id
                        },
                        credentials: entry.credentials.clone().or(nicnt_creds),
                    });
                }
            }
        }
        self.entries.extend(companion_entries);

        // Two-pass cross-link: first propagate SNPID/ContentDir onto credentialed entries,
        // then propagate credentials/SNPID/ContentDir onto uncredentialed ContentDir records.
        for _ in 0..2 {
            let snapshot = self.entries.clone();
            for entry in &mut self.entries {
                for donor in &snapshot {
                    if !identities_linkable(&entry.identity, &donor.identity) {
                        continue;
                    }
                    if entry.identity.snpid.is_none() && donor.identity.snpid.is_some() {
                        entry.identity.snpid = donor.identity.snpid.clone();
                    }
                    if entry.identity.content_dir.is_none() && donor.identity.content_dir.is_some()
                    {
                        entry.identity.content_dir = donor.identity.content_dir.clone();
                    }
                    if entry.credentials.is_none() && donor.credentials.is_some() {
                        entry.credentials = donor.credentials.clone();
                    }
                }
            }
        }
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
            let mut seen_ip = BTreeSet::new();
            let mut ip_candidates = Vec::new();
            if let Some(public_dir) = std::env::var_os("PUBLIC") {
                ip_candidates.push(
                    PathBuf::from(public_dir)
                        .join(r"Documents\Native Instruments\installed_products"),
                );
            }
            ip_candidates.push(PathBuf::from(
                r"C:\Users\Public\Documents\Native Instruments\installed_products",
            ));
            for ip in ip_candidates {
                if ip.is_dir() && seen_ip.insert(normalize_dir_key(&ip)) {
                    self.load_installed_products_dir(&ip);
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            self.load_service_center_dir(Path::new(
                "/Library/Application Support/Native Instruments/Service Center",
            ));
            self.load_plist_dir(Path::new("/Library/Preferences"));
            self.load_installed_products_dir(Path::new(
                "/Users/Shared/Native Instruments/installed_products",
            ));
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

/// Process-wide cached [`KeyStore`] discovered from standard host OS Native Access stores.
pub fn cached_keystore() -> &'static KeyStore {
    static OS_KEYSTORE: OnceLock<KeyStore> = OnceLock::new();
    OS_KEYSTORE.get_or_init(KeyStore::discover)
}

/// Resolve `JDX`/`HU` credentials for `path`, checking embedded `.nicnt` keys first and
/// only querying the cached OS [`KeyStore`] when `.nicnt` omits them.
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
    cached_keystore().resolve_for_path(path)
}

/// Inspect ancestors of `path` for a library `.nicnt` or `*_info.nkx` and return its
/// parsed [`LibraryIdentity`] (`SNPID`, `RegKey`, `Name`) without exposing key material.
pub fn inspect_path_identity(path: &Path) -> Option<LibraryIdentity> {
    let abs = std::path::absolute(path).ok();
    let canon = path.canonicalize().ok();
    for candidate in [canon.as_deref(), abs.as_deref(), Some(path)]
        .into_iter()
        .flatten()
    {
        if let Some((identity, _)) = inspect_ancestors(candidate) {
            return Some(identity);
        }
    }
    None
}

/// Read `<SNPID>`, `<RegKey>`, `<Name>`, and optional embedded `<JDX>`/`<HU>` from
/// a `.nicnt` (or `*_info.nkx` product XML) byte buffer.
pub fn parse_nicnt_metadata(bytes: &[u8]) -> (LibraryIdentity, Option<AccessCredentials>) {
    let bytes = strip_utf8_bom_bytes(bytes);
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
    let text = strip_utf8_bom_str(text);
    let mut blocks: Vec<&str> = Vec::new();
    // Multi-product XMLs (like NativeAccess.xml) wrap each entry in <Product>...</Product>.
    let mut rest = text;
    while let Some(start) = find_tag_start(rest, "<Product") {
        let after = &rest[start..];
        let Some(end) = find_ascii_case_insensitive(after, "</Product>") else {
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

/// Parse a macOS XML property list (`com.native-instruments.<RegKey>.plist`),
/// retaining every candidate path returned by [`macos_hfs_paths`] (both
/// `/Volumes/<BootVolume>/...` and root `/...` for colon-delimited HFS paths).
pub fn parse_plist_xml(text: &str, filename_stem: Option<&str>) -> Vec<RegisteredLibrary> {
    let text = strip_utf8_bom_str(text);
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
    let raw_content_dir = plist_string_value(text, "ContentDir");
    let credentials = plist_string_value(text, "JDX")
        .zip(plist_string_value(text, "HU"))
        .and_then(|(jdx, hu)| AccessCredentials::from_hex(&jdx, &hu));

    if snpid.is_none() && name.is_none() && raw_content_dir.is_none() && credentials.is_none() {
        return Vec::new();
    }

    match raw_content_dir {
        Some(raw) => {
            let mut dirs = macos_hfs_paths(&raw);
            if dirs.is_empty() {
                dirs.push(PathBuf::from(raw));
            }
            dirs.into_iter()
                .map(|dir| RegisteredLibrary {
                    identity: LibraryIdentity {
                        snpid: snpid.clone(),
                        reg_key: reg_key.clone(),
                        name: name.clone(),
                        content_dir: Some(dir),
                    },
                    credentials: credentials.clone(),
                })
                .collect()
        }
        None => vec![RegisteredLibrary {
            identity: LibraryIdentity {
                snpid,
                reg_key,
                name,
                content_dir: None,
            },
            credentials,
        }],
    }
}

/// Parse a Native Access 2 `installed_products/<Product>.json` file without external crates.
pub fn parse_installed_product_json(
    text: &str,
    filename_stem: Option<&str>,
) -> Vec<RegisteredLibrary> {
    let text = strip_utf8_bom_str(text);
    let pairs = json_string_pairs(text);
    let lookup = |wanted: &str| -> Option<String> {
        pairs.iter().find_map(|(k, v)| {
            let trimmed = v.trim();
            (k.eq_ignore_ascii_case(wanted) && !trimmed.is_empty()).then(|| trimmed.to_owned())
        })
    };

    let raw_dir = lookup("ContentDir").map(|v| {
        if v.contains('%') {
            expand_windows_env(&v)
        } else {
            v
        }
    });
    let snpid = lookup("SNPID");
    let json_reg_key = lookup("RegKey");
    let json_name = lookup("Name");
    let credentials = lookup("JDX")
        .zip(lookup("HU"))
        .and_then(|(jdx, hu)| AccessCredentials::from_hex(&jdx, &hu));

    if raw_dir.is_none() && snpid.is_none() && credentials.is_none() {
        return Vec::new();
    }

    let stem = filename_stem
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let reg_key = json_reg_key.or_else(|| stem.clone());
    let name = json_name.or(stem);

    match raw_dir {
        Some(raw) => {
            let dirs = if is_macos_hfs_colon_path(&raw) {
                let paths = macos_hfs_paths(&raw);
                if paths.is_empty() {
                    vec![PathBuf::from(raw)]
                } else {
                    paths
                }
            } else {
                vec![PathBuf::from(raw)]
            };
            dirs.into_iter()
                .map(|dir| RegisteredLibrary {
                    identity: LibraryIdentity {
                        snpid: snpid.clone(),
                        reg_key: reg_key.clone(),
                        name: name.clone(),
                        content_dir: Some(dir),
                    },
                    credentials: credentials.clone(),
                })
                .collect()
        }
        None => vec![RegisteredLibrary {
            identity: LibraryIdentity {
                snpid,
                reg_key,
                name,
                content_dir: None,
            },
            credentials,
        }],
    }
}

/// Parse Native Instruments library entries from a Wine `system.reg` / `user.reg` file.
pub fn parse_wine_reg(text: &str) -> Vec<RegisteredLibrary> {
    let text = strip_utf8_bom_str(text);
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

fn is_macos_hfs_colon_path(raw: &str) -> bool {
    !raw.starts_with('/')
        && !raw.contains('\\')
        && raw
            .split_once(':')
            .is_some_and(|(vol, rest)| vol.len() > 1 && !rest.starts_with('/'))
}

fn wine_service_center_dirs(drive_c: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for pf in ["Program Files", "Program Files (x86)"] {
        let candidate = drive_c
            .join(pf)
            .join("Common Files")
            .join("Native Instruments")
            .join("Service Center");
        if candidate.is_dir() {
            dirs.push(candidate);
        }
    }
    dirs
}

fn wine_installed_products_dirs(drive_c: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for users in ["users", "Users"] {
        for public in ["Public", "public"] {
            let candidate = drive_c
                .join(users)
                .join(public)
                .join("Documents")
                .join("Native Instruments")
                .join("installed_products");
            if candidate.is_dir() {
                dirs.push(candidate);
            }
        }
    }
    dirs
}

fn identities_linkable(a: &LibraryIdentity, b: &LibraryIdentity) -> bool {
    if let (Some(sa), Some(sb)) = (a.snpid.as_deref(), b.snpid.as_deref()) {
        return snpid_eq(sa, sb);
    }

    let str_eq = |x: Option<&str>, y: Option<&str>| match (x, y) {
        (Some(xs), Some(ys)) => xs.eq_ignore_ascii_case(ys),
        _ => false,
    };
    if str_eq(a.reg_key.as_deref(), b.reg_key.as_deref())
        || str_eq(a.reg_key.as_deref(), b.name.as_deref())
        || str_eq(a.name.as_deref(), b.reg_key.as_deref())
        || str_eq(a.name.as_deref(), b.name.as_deref())
    {
        return true;
    }

    match (a.content_dir.as_deref(), b.content_dir.as_deref()) {
        (Some(da), Some(db)) => normalize_dir_key(da) == normalize_dir_key(db),
        _ => false,
    }
}

fn inspect_ancestors(path: &Path) -> Option<(LibraryIdentity, Option<AccessCredentials>)> {
    path.ancestors()
        .skip(1)
        .take(MAX_ANCESTOR_DEPTH)
        .find_map(inspect_library_dir)
}

fn inspect_library_dir(parent: &Path) -> Option<(LibraryIdentity, Option<AccessCredentials>)> {
    let read_dir = std::fs::read_dir(parent).ok()?;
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

fn strip_utf8_bom_bytes(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

fn strip_utf8_bom_str(text: &str) -> &str {
    text.strip_prefix('\u{FEFF}').unwrap_or(text)
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return Some(0);
    }
    hb.windows(nb.len())
        .position(|w| w.eq_ignore_ascii_case(nb))
}

fn xml_tag_bytes(bytes: &[u8], tag: &[u8]) -> Option<String> {
    let bytes = strip_utf8_bom_bytes(bytes);
    let open = [b"<", tag, b">"].concat();
    let close = [b"</", tag, b">"].concat();
    let start = bytes
        .windows(open.len())
        .position(|w| w.eq_ignore_ascii_case(&open))?
        + open.len();
    let rest = bytes.get(start..)?;
    let end = rest
        .windows(close.len())
        .position(|w| w.eq_ignore_ascii_case(&close))?;
    let text = std::str::from_utf8(rest.get(..end)?.trim_ascii()).ok()?;
    let unescaped = unescape_xml(text);
    (!unescaped.is_empty()).then_some(unescaped)
}

fn xml_tag_str(text: &str, tag: &str) -> Option<String> {
    xml_tag_bytes(text.as_bytes(), tag.as_bytes())
}

fn find_tag_start(haystack: &str, prefix: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(rel) = find_ascii_case_insensitive(&haystack[offset..], prefix) {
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
    let start = find_ascii_case_insensitive(text, &needle)? + needle.len();
    let rest = text.get(start..)?.trim_start();
    if rest.len() < "<string>".len() || !rest[.."<string>".len()].eq_ignore_ascii_case("<string>") {
        return None;
    }
    let after_open = &rest["<string>".len()..];
    let end = find_ascii_case_insensitive(after_open, "</string>")?;
    let value = &after_open[..end];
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
    // Format: `<ValueName>    REG_SZ    <ValueData>` or `<ValueName>    REG_EXPAND_SZ    <ValueData>`
    let (name_part, rest, expand) = if let Some((n, r)) = line.split_once("REG_EXPAND_SZ") {
        (n, r, true)
    } else if let Some((n, r)) = line.split_once("REG_SZ") {
        (n, r, false)
    } else {
        return None;
    };
    if !name_part.ends_with([' ', '\t']) || (!rest.is_empty() && !rest.starts_with([' ', '\t'])) {
        return None;
    }
    let key = name_part.trim();
    if key.is_empty() {
        return None;
    }
    let raw_val = rest.trim();
    let val = if expand {
        expand_windows_env(raw_val)
    } else {
        raw_val.to_owned()
    };
    Some((key.to_owned(), val))
}

fn expand_windows_env(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('%') else {
            out.push('%');
            out.push_str(after_open);
            return out;
        };
        let var_name = &after_open[..close];
        if var_name.is_empty() {
            out.push_str("%%");
        } else if let Some(val) = lookup_windows_env_var(var_name) {
            out.push_str(&val);
        } else {
            out.push('%');
            out.push_str(var_name);
            out.push('%');
        }
        rest = &after_open[close + 1..];
    }
    out.push_str(rest);
    out
}

fn lookup_windows_env_var(name: &str) -> Option<String> {
    if let Some(val) = std::env::var(name).ok().filter(|v| !v.is_empty()) {
        return Some(val);
    }
    for (k, v) in std::env::vars() {
        if k.eq_ignore_ascii_case(name) && !v.is_empty() {
            return Some(v);
        }
    }
    let fallback = match name.to_ascii_uppercase().as_str() {
        "PUBLIC" => r"C:\Users\Public",
        "USERPROFILE" => r"C:\Users\Default",
        "PROGRAMFILES" => r"C:\Program Files",
        "PROGRAMFILES(X86)" => r"C:\Program Files (x86)",
        "COMMONPROGRAMFILES" => r"C:\Program Files\Common Files",
        "COMMONPROGRAMFILES(X86)" => r"C:\Program Files (x86)\Common Files",
        "PROGRAMDATA" | "ALLUSERSPROFILE" => r"C:\ProgramData",
        "SYSTEMDRIVE" => "C:",
        _ => return None,
    };
    Some(fallback.to_owned())
}

fn read_hex4(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<u16> {
    let mut val = 0u16;
    for _ in 0..4 {
        let ch = chars.next()?;
        if !ch.is_ascii() {
            return None;
        }
        let nib = hex_nibble(ch as u8)?;
        val = (val << 4) | u16::from(nib);
    }
    Some(val)
}

fn parse_json_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<String> {
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => {
                let esc = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let hi = read_hex4(chars)?;
                        if (0xD800..=0xDBFF).contains(&hi) {
                            let mut lookahead = chars.clone();
                            if lookahead.next() == Some('\\') && lookahead.next() == Some('u') {
                                if let Some(lo) = read_hex4(&mut lookahead)
                                    .filter(|lo| (0xDC00..=0xDFFF).contains(lo))
                                {
                                    let cp = 0x10000
                                        + (u32::from(hi - 0xD800) << 10)
                                        + u32::from(lo - 0xDC00);
                                    if let Some(ch) = char::from_u32(cp) {
                                        *chars = lookahead;
                                        out.push(ch);
                                        continue;
                                    }
                                }
                            }
                            out.push('\u{FFFD}');
                        } else if let Some(ch) = char::from_u32(u32::from(hi)) {
                            out.push(ch);
                        } else {
                            out.push('\u{FFFD}');
                        }
                    }
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn json_string_pairs(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut depth = 0usize;
    let mut array_depth = 0usize;
    while let Some(&ch) = chars.peek() {
        match ch {
            '{' => {
                depth = depth.saturating_add(1);
                let _ = chars.next();
            }
            '}' => {
                depth = depth.saturating_sub(1);
                let _ = chars.next();
            }
            '[' => {
                array_depth = array_depth.saturating_add(1);
                let _ = chars.next();
            }
            ']' => {
                array_depth = array_depth.saturating_sub(1);
                let _ = chars.next();
            }
            '"' => {
                let Some(key) = parse_json_string(&mut chars) else {
                    break;
                };
                if depth != 1 || array_depth != 0 {
                    continue;
                }
                while chars.peek().is_some_and(char::is_ascii_whitespace) {
                    let _ = chars.next();
                }
                if chars.peek() != Some(&':') {
                    continue;
                }
                let _ = chars.next();
                while chars.peek().is_some_and(char::is_ascii_whitespace) {
                    let _ = chars.next();
                }
                if chars.peek() == Some(&'"') {
                    let Some(val) = parse_json_string(&mut chars) else {
                        break;
                    };
                    pairs.push((key, val));
                }
            }
            _ => {
                let _ = chars.next();
            }
        }
    }
    pairs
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
    let env_prefix = std::env::var_os("WINEPREFIX").map(PathBuf::from);
    discover_wine_prefixes_with_env(home, env_prefix.as_deref())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn discover_wine_prefixes_with_env(home: &Path, wineprefix_env: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = wineprefix_env.map(Path::to_path_buf).into_iter().collect();
    out.push(home.join(".wine"));
    for parent in [
        ".local/share/wineprefixes",
        "WinePrefixes",
        "wineprefixes",
        ".local/share/bottles/bottles",
        ".var/app/com.usebottles.bottles/data/bottles/bottles",
        "Games",
        "Games/Heroic/Prefixes",
        ".local/share/lutris/prefixes",
        ".local/share/lutris/runners",
        ".config/heroic/Prefixes",
        ".var/app/com.heroicgameslauncher.hgl/config/heroic/Prefixes",
    ] {
        for dir in child_dirs(&home.join(parent)) {
            out.push(dir.join("prefix"));
            out.push(dir.join("pfx"));
            out.push(dir);
        }
    }
    for compat in [
        ".steam/steam/steamapps/compatdata",
        ".local/share/Steam/steamapps/compatdata",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/compatdata",
    ] {
        for dir in child_dirs(&home.join(compat)) {
            out.push(dir.join("pfx"));
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|p| {
        let drive_c = p.join("drive_c");
        let valid = p.join("system.reg").is_file()
            || p.join("user.reg").is_file()
            || !wine_installed_products_dirs(&drive_c).is_empty()
            || !wine_service_center_dirs(&drive_c).is_empty();
        valid && seen.insert(normalize_dir_key(p))
    });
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
    fn parse_plist_xml_retains_both_volumes_and_boot_root_hfs_paths() {
        let jdx_hex = "cc".repeat(32);
        let hu_hex = "dd".repeat(16);
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
    <key>ContentDir</key>
    <string>Macintosh HD:Users:Shared:Mallet Flux:</string>
    <key>JDX</key>
    <string>{jdx_hex}</string>
    <key>HU</key>
    <string>{hu_hex}</string>
</dict>
</plist>"#
        );
        let entries = parse_plist_xml(&xml, Some("com.native-instruments.Mallet Flux"));
        assert_eq!(entries.len(), 2);
        let dirs: Vec<&Path> = entries
            .iter()
            .filter_map(|e| e.identity.content_dir.as_deref())
            .collect();
        assert_eq!(
            dirs,
            vec![
                Path::new("/Volumes/Macintosh HD/Users/Shared/Mallet Flux"),
                Path::new("/Users/Shared/Mallet Flux"),
            ]
        );

        // Resolving a boot-volume `/Users/Shared/...` path directly by ContentDir works without `.nicnt`.
        let mut store = KeyStore::new();
        store.extend(entries);
        let boot_patch = Path::new("/Users/Shared/Mallet Flux/Instruments/Mallet Flux Single.nki");
        let resolved = store
            .resolve_for_path(boot_patch)
            .expect("boot-volume /Users/Shared ContentDir must resolve");
        assert_eq!(resolved.jdx, [0xCC; 32]);
        assert_eq!(resolved.hu, [0xDD; 16]);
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
    fn native_access_2_installed_products_json_scans_nicnt_and_links_wine_and_host_stores() {
        let root = temp_dir("na2-installed-products");
        let lib_host = root.join("Libraries/Mallet Flux");
        let patch_host = lib_host.join("Instruments/Mallet Flux Single.nki");
        let detached_patch = root.join("Detached/UserSave.nki");
        let ip_dir = root.join("installed_products");
        let sc_dir = root.join("Service Center");
        std::fs::create_dir_all(patch_host.parent().unwrap()).unwrap();
        std::fs::create_dir_all(detached_patch.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&ip_dir).unwrap();
        std::fs::create_dir_all(&sc_dir).unwrap();
        std::fs::write(&patch_host, b"").unwrap();
        std::fs::write(&detached_patch, b"").unwrap();

        // Case A: NA2 `installed_products/Mallet Flux.json` supplies ContentDir (whose `.nicnt`
        // holds `<SNPID>mf9</SNPID>` without keys), while Service Center XML holds `<SNPID>MF9</SNPID>`
        // + `<JDX>`/`<HU>` without ContentDir. Removing `.nicnt` later still resolves by linked ContentDir!
        std::fs::write(
            lib_host.join("Mallet Flux.nicnt"),
            b"<ProductHints><Product><SNPID>mf9</SNPID><Name>Mallet Flux</Name></Product></ProductHints>",
        )
        .unwrap();
        std::fs::write(
            ip_dir.join("Mallet Flux.json"),
            format!(
                "{{\n  \"ContentDir\": \"{}\",\n  \"Version\": 2\n}}\n",
                lib_host.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        // Unrelated JSON in the same folder must be ignored cleanly.
        std::fs::write(ip_dir.join("unrelated.json"), r#"{"foo": "bar"}"#).unwrap();

        let jdx_a = "42".repeat(32);
        let hu_a = "24".repeat(16);
        std::fs::write(
            sc_dir.join("NativeAccess.xml"),
            format!(
                "<ProductHints><Product><SNPID>MF9</SNPID><JDX>{jdx_a}</JDX><HU>{hu_a}</HU></Product></ProductHints>"
            ),
        )
        .unwrap();

        let store = KeyStore::from_config(&DiscoveryConfig {
            service_center_dirs: vec![sc_dir],
            installed_products_dirs: vec![ip_dir],
            query_os: false,
            ..DiscoveryConfig::default()
        });
        assert_eq!(store.resolve_for_path(&patch_host).unwrap().jdx, [0x42; 32]);
        std::fs::remove_file(lib_host.join("Mallet Flux.nicnt")).unwrap();
        assert_eq!(
            store
                .resolve_for_path(&patch_host)
                .expect("linked NA2 ContentDir resolves even without .nicnt")
                .hu,
            [0x24; 16]
        );

        // Case B: Wine prefix `drive_c/users/Public/Documents/Native Instruments/installed_products/*.json`
        // points via `Z:\...` to a library whose `.nicnt` carries embedded keys, making those keys
        // discoverable by SNPID for a detached user preset outside ContentDir.
        let prefix = root.join("wine");
        let wine_ip =
            prefix.join("drive_c/users/Public/Documents/Native Instruments/installed_products");
        let lib_wine = root.join("WineLibs/Electric Keys");
        std::fs::create_dir_all(&wine_ip).unwrap();
        std::fs::create_dir_all(&lib_wine).unwrap();
        let jdx_b = "9a".repeat(32);
        let hu_b = "bc".repeat(16);
        std::fs::write(
            lib_wine.join("Electric Keys.nicnt"),
            format!(
                "<ProductHints><SNPID>ek8</SNPID><Name>Electric Keys</Name><JDX>{jdx_b}</JDX><HU>{hu_b}</HU></ProductHints>"
            ),
        )
        .unwrap();
        std::fs::write(
            detached_patch.parent().unwrap().join("DetachedRef.nicnt"),
            b"<ProductHints><SNPID>EK8</SNPID></ProductHints>",
        )
        .unwrap();
        let z_path = format!("Z:{}", lib_wine.to_string_lossy().replace('/', "\\\\"));
        std::fs::write(
            wine_ip.join("Electric Keys.json"),
            format!("{{\"ContentDir\": \"{z_path}\"}}"),
        )
        .unwrap();

        let wine_store = KeyStore::from_config(&DiscoveryConfig::from_roots(&[prefix], false));
        let creds_b = wine_store.resolve_for_path(&detached_patch).expect(
            "Wine NA2 installed_products should index ContentDir .nicnt keys into KeyStore",
        );
        assert_eq!(creds_b.jdx, [0x9A; 32]);
        assert_eq!(creds_b.hu, [0xBC; 16]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_windows_reg_query_output_including_reg_expand_sz_and_embedded_priority() {
        let jdx_os = "22".repeat(32);
        let hu_os = "33".repeat(16);
        let query = format!(
            "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Native Instruments\\Concert Harp\r\n    ContentDir    REG_EXPAND_SZ    %PUBLIC%\\Documents\\Concert Harp\\\r\n    JDX    REG_SZ    {jdx_os}\r\n    HU    REG_SZ    {hu_os}\r\n    SNPID    REG_SZ    b12\r\n\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Native Instruments\\Studio Organ\r\n    ContentDir    REG_EXPAND_SZ    %PROGRAMFILES%\\Native Instruments\\Studio Organ\r\n    SNPID    REG_EXPAND_SZ    %USERPROFILE%\r\n"
        );
        let entries = parse_windows_reg_query(&query);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].identity.reg_key.as_deref(), Some("Concert Harp"));
        assert_eq!(entries[0].identity.snpid.as_deref(), Some("b12"));
        let expected_pub = lookup_windows_env_var("PUBLIC").unwrap();
        assert_eq!(
            entries[0].identity.content_dir.as_deref(),
            Some(Path::new(&format!(
                "{expected_pub}\\Documents\\Concert Harp\\"
            )))
        );
        let expected_pf = lookup_windows_env_var("PROGRAMFILES").unwrap();
        assert_eq!(
            entries[1].identity.content_dir.as_deref(),
            Some(Path::new(&format!(
                "{expected_pf}\\Native Instruments\\Studio Organ"
            )))
        );
        assert!(!entries[1]
            .identity
            .snpid
            .as_deref()
            .unwrap()
            .contains("%USERPROFILE%"));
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

    #[test]
    fn json_parser_preserves_escapes_after_lone_high_surrogates_and_ignores_nested_objects() {
        let jdx_top = "ab".repeat(32);
        let hu_top = "cd".repeat(16);
        let jdx_nested = "11".repeat(32);
        let hu_nested = "22".repeat(16);
        let json = format!(
            "{{\n  \"Note\": \"lone-quote:\\uD800\\\"key, lone-slash:\\uD800\\\\\",\n  \"BmpAfterLone\": \"\\uD800\\u0041, pair:\\uD83D\\uDE00\",\n  \"Dependency\": {{\n    \"SNPID\": \"999\",\n    \"Name\": \"Nested Wrong\",\n    \"ContentDir\": \"/wrong/nested/path\",\n    \"JDX\": \"{jdx_nested}\",\n    \"HU\": \"{hu_nested}\"\n  }},\n  \"List\": [{{\"ContentDir\": \"/wrong/array/path\"}}],\n  \"Name\": \"Top {{Brace}} Lib\",\n  \"SNPID\": \"a7f\",\n  \"ContentDir\": \"/right/top/path\",\n  \"JDX\": \"{jdx_top}\",\n  \"HU\": \"{hu_top}\"\n}}"
        );
        let pairs = json_string_pairs(&json);
        assert_eq!(
            pairs
                .iter()
                .find(|(k, _)| k == "Note")
                .map(|(_, v)| v.as_str()),
            Some("lone-quote:\u{FFFD}\"key, lone-slash:\u{FFFD}\\")
        );
        assert_eq!(
            pairs
                .iter()
                .find(|(k, _)| k == "BmpAfterLone")
                .map(|(_, v)| v.as_str()),
            Some("\u{FFFD}A, pair:\u{1F600}")
        );
        assert!(!pairs.iter().any(|(_, v)| v.contains("wrong")));

        let parsed = parse_installed_product_json(&json, Some("Fallback"));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].identity.snpid.as_deref(), Some("a7f"));
        assert_eq!(parsed[0].identity.name.as_deref(), Some("Top {Brace} Lib"));
        assert_eq!(
            parsed[0].identity.content_dir.as_deref(),
            Some(Path::new("/right/top/path"))
        );
        assert_eq!(parsed[0].credentials.as_ref().unwrap().jdx, [0xAB; 32]);
        assert_eq!(parsed[0].credentials.as_ref().unwrap().hu, [0xCD; 16]);
    }

    #[test]
    fn parses_case_insensitive_xml_tags_and_utf8_bom_in_nicnt_and_service_center() {
        let jdx = "42".repeat(32);
        let hu = "99".repeat(16);
        let nicnt_bytes = format!(
            "\u{FEFF}<ProductHints><product><snpid>ab3</snpid><name>Case Mix Lib</name><jdx>{jdx}</jdx><hu>{hu}</hu></product></ProductHints>"
        );
        let (id, creds) = parse_nicnt_metadata(nicnt_bytes.as_bytes());
        assert_eq!(id.snpid.as_deref(), Some("ab3"));
        assert_eq!(id.name.as_deref(), Some("Case Mix Lib"));
        let creds = creds.expect("lowercase <jdx>/<hu> with UTF-8 BOM must parse");
        assert_eq!(creds.jdx, [0x42; 32]);
        assert_eq!(creds.hu, [0x99; 16]);

        let sc_xml = format!(
            "\u{FEFF}<?xml version=\"1.0\"?>\
             <ProductHints>\
               <product><snpid>c01</snpid><name>Lower SC</name><jdx>{jdx}</jdx><hu>{hu}</hu></product>\
             </ProductHints>"
        );
        let entries = parse_service_center_xml(&sc_xml);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].identity.snpid.as_deref(), Some("c01"));
        assert_eq!(entries[0].identity.name.as_deref(), Some("Lower SC"));
        assert_eq!(entries[0].credentials.as_ref().unwrap().jdx, [0x42; 32]);
        assert_eq!(entries[0].credentials.as_ref().unwrap().hu, [0x99; 16]);

        let plist = format!(
            "\u{FEFF}<plist><dict>\
               <key>snpid</key><string>p11</string>\
               <key>jdx</key><string>{jdx}</string>\
               <key>hu</key><string>{hu}</string>\
             </dict></plist>"
        );
        let plist_entries = parse_plist_xml(&plist, Some("com.native-instruments.CasePlist"));
        assert_eq!(plist_entries.len(), 1);
        assert_eq!(plist_entries[0].identity.snpid.as_deref(), Some("p11"));
        assert_eq!(
            plist_entries[0].credentials.as_ref().unwrap().jdx,
            [0x42; 32]
        );
    }

    #[test]
    fn from_roots_discovers_mounted_windows_dual_boot_drive_layout() {
        let base = temp_dir("mounted-win-drive");
        let win_root = base.join("mnt_windows");
        let sc_dir = win_root.join("Program Files/Common Files/Native Instruments/Service Center");
        let ip_dir = win_root.join("Users/Public/Documents/Native Instruments/installed_products");
        let lib_dir = base.join("Libraries/MountedLib");
        std::fs::create_dir_all(&sc_dir).unwrap();
        std::fs::create_dir_all(&ip_dir).unwrap();
        std::fs::create_dir_all(lib_dir.join("Instruments")).unwrap();

        let jdx = "5a".repeat(32);
        let hu = "c3".repeat(16);
        std::fs::write(
            sc_dir.join("MountedLib.xml"),
            format!(
                "<ProductHints><Product><SNPID>m01</SNPID><Name>Mounted Lib</Name><JDX>{jdx}</JDX><HU>{hu}</HU></Product></ProductHints>"
            ),
        )
        .unwrap();
        std::fs::write(
            ip_dir.join("MountedLib.json"),
            format!(
                "{{\"ContentDir\": \"{}\", \"SNPID\": \"m01\"}}",
                lib_dir.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let patch = lib_dir.join("Instruments/Patch.nki");
        std::fs::write(&patch, b"").unwrap();

        let store = KeyStore::from_config(&DiscoveryConfig::from_roots(&[win_root], false));
        let creds = store
            .resolve_for_path(&patch)
            .expect("mounted Windows drive root must resolve credentials");
        assert_eq!(creds.jdx, [0x5a; 32]);
        assert_eq!(creds.hu, [0xc3; 16]);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn discovers_wine_bottles_flatpak_lutris_heroic_and_proton_prefixes() {
        let home = temp_dir("wine-prefix-discovery");
        let env_pfx = home.join("custom-env-wine");
        let dot_wine = home.join(".wine");
        let bottles = home.join(".local/share/bottles/bottles/Audio");
        let flatpak_bottles =
            home.join(".var/app/com.usebottles.bottles/data/bottles/bottles/Studio");
        let wine_prefixes = home.join("WinePrefixes/NativeAccess");
        let lutris_games = home.join("Games/native-access");
        let heroic = home.join(".config/heroic/Prefixes/AudioTools/pfx");
        let proton = home.join(".local/share/Steam/steamapps/compatdata/12345/pfx");
        let sc_only = home.join(".local/share/wineprefixes/ServiceCenterOnly");

        for p in [
            &env_pfx,
            &dot_wine,
            &bottles,
            &flatpak_bottles,
            &wine_prefixes,
            &lutris_games,
            &heroic,
            &proton,
        ] {
            std::fs::create_dir_all(p).unwrap();
            std::fs::write(p.join("system.reg"), "WINE REGISTRY Version 2\n").unwrap();
        }
        std::fs::create_dir_all(
            sc_only.join("drive_c/Program Files/Common Files/Native Instruments/Service Center"),
        )
        .unwrap();

        let found = discover_wine_prefixes_with_env(&home, Some(&env_pfx));
        let keys: BTreeSet<String> = found.iter().map(|p| normalize_dir_key(p)).collect();
        for expected in [
            &env_pfx,
            &dot_wine,
            &bottles,
            &flatpak_bottles,
            &wine_prefixes,
            &lutris_games,
            &heroic,
            &proton,
            &sc_only,
        ] {
            assert!(
                keys.contains(&normalize_dir_key(expected)),
                "expected Wine prefix {} to be discovered; got {:?}",
                expected.display(),
                found
            );
        }

        let _ = std::fs::remove_dir_all(&home);
    }
}
