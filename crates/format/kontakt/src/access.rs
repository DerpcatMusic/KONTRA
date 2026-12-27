//! Library access: the keystream a library's own `.nicnt` describes, for its
//! encrypted presets and archive members. Keys are never logged or kept.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ni_file::access::{
    DiscoveryConfig, KeyStore, LibraryIdentity, inspect_path_identity, resolve_credentials_for_path,
};
use ni_file::nis::LibraryKey;

/// Maximum `.nicnt` prefix scanned for `<JDX>` / `<HU>` registration tags.
const NICNT_SCAN_BYTES: u64 = 256 * 1024;
/// Maximum cached root-scoped [`KeyStore`] snapshots kept in process memory.
const MAX_KEYSTORE_CACHE_ENTRIES: usize = 32;
/// Maximum cached expanded 64 KiB keystreams kept in process memory (256 × 64 KiB = 16 MiB).
const MAX_KEYSTREAM_CACHE_ENTRIES: usize = 256;

/// One-way 256-bit Davies-Meyer AES-256 commitment to `(jdx, hu)` used as the
/// keystream cache lookup key so raw `JDX`/`HU` material is never stored in the map.
/// Deliberately not `Debug`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct KeystreamDigest([u8; 32]);

type KeystoreCache = Mutex<Vec<(Vec<PathBuf>, Arc<KeyStore>)>>;
type KeystreamCache = Mutex<Vec<(KeystreamDigest, Arc<[u8]>)>>;

fn roots_keystore_cache() -> &'static KeystoreCache {
    static CACHE: OnceLock<KeystoreCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn keystream_cache() -> &'static KeystreamCache {
    static CACHE: OnceLock<KeystreamCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Clears process-wide root [`KeyStore`] and expanded keystream caches (for rescans and tests).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn clear_caches() {
    roots_keystore_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    keystream_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}

fn normalize_roots_key(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(roots.len());
    for root in roots {
        let norm = root
            .canonicalize()
            .or_else(|_| std::path::absolute(root))
            .unwrap_or_else(|_| root.clone());
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    out
}

/// Returns a cached [`Arc<KeyStore>`] for `roots`, building it once on cache miss
/// without holding the cache mutex during filesystem I/O.
fn keystore_for_roots(roots: &[PathBuf]) -> Arc<KeyStore> {
    let key = normalize_roots_key(roots);
    {
        let mut cache = roots_keystore_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pos) = cache.iter().position(|(k, _)| k == &key) {
            let entry = cache.remove(pos);
            let store = Arc::clone(&entry.1);
            cache.insert(0, entry);
            return store;
        }
    }
    let built = Arc::new(KeyStore::from_config(&DiscoveryConfig::from_roots(
        roots, false,
    )));
    let mut cache = roots_keystore_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(pos) = cache.iter().position(|(k, _)| k == &key) {
        let entry = cache.remove(pos);
        let store = Arc::clone(&entry.1);
        cache.insert(0, entry);
        return store;
    }
    cache.insert(0, (key, Arc::clone(&built)));
    if cache.len() > MAX_KEYSTORE_CACHE_ENTRIES {
        cache.truncate(MAX_KEYSTORE_CACHE_ENTRIES);
    }
    built
}

/// Parsed metadata and optional decryption keystream from a `.nicnt` file.
pub(crate) struct NicntInfo {
    pub snpid: String,
    pub name: Option<String>,
    pub keystream: Option<Arc<[u8]>>,
}

/// Process-wide cached host OS [`KeyStore`] so keyless preset and `.nicnt`
/// probes reuse discovered Native Access credentials without re-querying OS stores.
fn host_keystore() -> &'static KeyStore {
    static HOST_KEYSTORE: OnceLock<&'static KeyStore> = OnceLock::new();
    HOST_KEYSTORE.get_or_init(ni_file::access::cached_keystore)
}

/// Reads `<SNPID>`, `<Name>`, and `<JDX>`/`<HU>` keystream from a `.nicnt` file,
/// falling back to cached Native Access registration stores when `.nicnt` omits keys.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn read_nicnt(path: &Path) -> Option<NicntInfo> {
    read_nicnt_with_roots(path, &[])
}

/// Reads `<SNPID>`, `<Name>`, and `<JDX>`/`<HU>` keystream from a `.nicnt` file,
/// falling back to the cached `roots` [`KeyStore`] and host OS Native Access stores
/// when `.nicnt` omits embedded keys.
pub(crate) fn read_nicnt_with_roots(path: &Path, roots: &[PathBuf]) -> Option<NicntInfo> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(NICNT_SCAN_BYTES).read_to_end(&mut bytes))
        .ok()?;
    let snpid = text_tag(&bytes, b"SNPID")?;
    let name = text_tag(&bytes, b"Name");
    let keystream = field::<32>(&bytes, b"JDX")
        .zip(field::<16>(&bytes, b"HU"))
        .or_else(|| {
            if !roots.is_empty() {
                let store = keystore_for_roots(roots);
                let abs = std::path::absolute(path).ok();
                let canon = path.canonicalize().ok();
                let primary = canon.as_deref().or(abs.as_deref()).unwrap_or(path);
                let alt = abs.as_deref().unwrap_or(path);
                if let Some(c) = resolve_with_candidates(&store, primary, alt) {
                    return Some((c.jdx, c.hu));
                }
            }
            resolve_credentials_for_path(path).map(|c| (c.jdx, c.hu))
        })
        .map(|(key, iv)| expand(key, iv));
    Some(NicntInfo {
        snpid,
        name,
        keystream,
    })
}

/// Wraps an already expanded 64 KiB keystream as an `ni_file::nis::LibraryKey`.
pub(crate) fn key_from_stream(stream: Arc<[u8]>) -> Arc<dyn LibraryKey> {
    Arc::new(Key(stream))
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

fn text_tag(bytes: &[u8], tag: &[u8]) -> Option<String> {
    let bytes = strip_utf8_bom(bytes);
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
    (!text.is_empty()).then(|| text.to_owned())
}

/// The keystream of the library `path` belongs to, for presets.
pub(crate) fn library_key(path: &Path) -> Result<Arc<dyn LibraryKey>, String> {
    Ok(Arc::new(Key(keystream(path)?)))
}

/// The 64 KiB keystream of the library `path` belongs to; searches ancestors up
/// to the library root depth for a `.nicnt` carrying `<JDX>` and `<HU>` tags,
/// then falls back to configured roots and OS Native Access registration stores.
pub(crate) fn keystream(path: &Path) -> Result<Arc<[u8]>, String> {
    let roots = crate::samples::search_roots();
    keystream_with_roots(path, &roots)
}

/// Resolves the 64 KiB keystream for `path` using ancestor `.nicnt` tags first,
/// then configured `roots` (Service Center XMLs, NA2 `installed_products/*.json`,
/// Wine prefixes, `.reg`/`.plist`), and finally the cached host OS [`KeyStore`].
pub(crate) fn keystream_with_roots(path: &Path, roots: &[PathBuf]) -> Result<Arc<[u8]>, String> {
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let canon = path.canonicalize().ok();
    let primary = canon.as_deref().unwrap_or(&abs);
    let primary_err = match keystream_for(primary) {
        Ok(stream) => return Ok(stream),
        Err(err) => err,
    };
    if primary != abs
        && let Ok(stream) = keystream_for(&abs)
    {
        return Ok(stream);
    }
    if !roots.is_empty() {
        let store = keystore_for_roots(roots);
        if let Some(creds) = resolve_with_candidates(&store, primary, &abs) {
            return Ok(expand(creds.jdx, creds.hu));
        }
    }
    if let Some(creds) = resolve_with_candidates(host_keystore(), primary, &abs) {
        return Ok(expand(creds.jdx, creds.hu));
    }
    let identity = inspect_path_identity(primary).or_else(|| {
        (primary != abs)
            .then(|| inspect_path_identity(&abs))
            .flatten()
    });
    Err(format_missing_key_error(
        &primary_err,
        identity.as_ref(),
        roots,
    ))
}

fn format_missing_key_error(
    primary_err: &str,
    identity: Option<&LibraryIdentity>,
    roots: &[PathBuf],
) -> String {
    let mut details = Vec::new();
    if let Some(id) = identity {
        if let Some(name) = id.name.as_deref() {
            details.push(format!("Name={name:?}"));
        }
        if let Some(snpid) = id.snpid.as_deref() {
            details.push(format!("SNPID={snpid}"));
        }
    }
    let mut stores = vec!["ancestor .nicnt".to_owned()];
    if !roots.is_empty() {
        stores.push(format!("{} configured search root(s)", roots.len()));
    }
    stores.push("host OS Native Access / Service Center / Wine stores".to_owned());

    if details.is_empty() {
        format!("{primary_err} (checked: {})", stores.join(", "))
    } else {
        format!(
            "{primary_err} [library: {}] (checked: {})",
            details.join(", "),
            stores.join(", ")
        )
    }
}

/// Resolves the 64 KiB keystream for `path` against an explicit [`KeyStore`].
#[cfg(test)]
pub(crate) fn keystream_with_store(path: &Path, store: &KeyStore) -> Result<Arc<[u8]>, String> {
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let canon = path.canonicalize().ok();
    let primary = canon.as_deref().unwrap_or(&abs);
    if let Some(creds) = resolve_with_candidates(store, primary, &abs) {
        return Ok(expand(creds.jdx, creds.hu));
    }
    Err(format!(
        "no library access keys found for {}",
        path.display()
    ))
}

fn resolve_with_candidates(
    store: &KeyStore,
    primary: &Path,
    abs: &Path,
) -> Option<ni_file::access::AccessCredentials> {
    store.resolve_for_path(primary).or_else(|| {
        (primary != abs)
            .then(|| store.resolve_for_path(abs))
            .flatten()
    })
}

fn keystream_for(path: &Path) -> Result<Arc<[u8]>, String> {
    let mut saw_nicnt = None;
    for parent in path.ancestors().skip(1).take(crate::resources::DEPTH) {
        let Ok(read_dir) = std::fs::read_dir(parent) else {
            continue;
        };
        let mut files: Vec<_> = read_dir
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|f| {
                f.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("nicnt"))
            })
            .collect();
        files.sort();
        for file in files {
            // Product XML precedes artwork.
            let mut bytes = Vec::new();
            File::open(&file)
                .and_then(|f| f.take(NICNT_SCAN_BYTES).read_to_end(&mut bytes))
                .map_err(|e| format!("reading {}: {e}", file.display()))?;
            if let (Some(key), Some(iv)) = (field::<32>(&bytes, b"JDX"), field::<16>(&bytes, b"HU"))
            {
                return Ok(expand(key, iv));
            }
            if saw_nicnt.is_none() {
                saw_nicnt = Some(file);
            }
        }
        // Stop climbing once we found a library `.nicnt` at this level.
        if saw_nicnt.is_some() {
            break;
        }
    }
    if let Some(nicnt) = saw_nicnt {
        Err(format!(
            "{} has no <JDX>/<HU> library access keys for {}",
            nicnt.display(),
            path.display()
        ))
    } else {
        Err(format!(
            "no .nicnt access data found for {}",
            path.display()
        ))
    }
}

/// Exactly `N` hex-encoded bytes inside `<tag>…</tag>` (ASCII case-insensitive).
fn field<const N: usize>(bytes: &[u8], tag: &[u8]) -> Option<[u8; N]> {
    let bytes = strip_utf8_bom(bytes);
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
    let text = rest.get(..end)?.trim_ascii();
    if text.len() != N * 2 {
        return None;
    }
    let mut out = [0; N];
    for (dest, pair) in out.iter_mut().zip(text.as_chunks::<2>().0) {
        *dest = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn keystream_digest(cipher: &aes::Aes256, iv: [u8; 16]) -> KeystreamDigest {
    use aes::cipher::BlockEncrypt;
    let mut b0 = iv.into();
    cipher.encrypt_block(&mut b0);
    let mut iv1 = iv;
    for byte in &mut iv1 {
        *byte ^= 0x5c;
    }
    let mut b1 = iv1.into();
    cipher.encrypt_block(&mut b1);
    let mut out = [0u8; 32];
    let (lo, hi) = out.split_at_mut(16);
    for ((dst, enc), orig) in lo.iter_mut().zip(b0.iter()).zip(iv.iter()) {
        *dst = enc ^ orig;
    }
    for ((dst, enc), orig) in hi.iter_mut().zip(b1.iter()).zip(iv1.iter()) {
        *dst = enc ^ orig;
    }
    KeystreamDigest(out)
}

fn expand_uncached(cipher: &aes::Aes256, iv: [u8; 16]) -> Arc<[u8]> {
    use aes::cipher::BlockEncrypt;
    let mut counter = u128::from_be_bytes(iv);
    let mut stream = vec![0u8; 65_536];
    let mut seed = 0x608d_a0a2_u32;
    for chunk in stream.as_chunks_mut::<16>().0 {
        let mut block = counter.to_be_bytes().into();
        cipher.encrypt_block(&mut block);
        for (out, value) in chunk.iter_mut().zip(block) {
            seed = seed.wrapping_mul(0x343fd).wrapping_add(0x0026_9ec3);
            *out = value ^ (seed >> 16) as u8;
        }
        counter = counter.wrapping_add(1);
    }
    stream.into()
}

/// AES-256 counter stream mixed with an LCG, expanded once and memoized in a
/// bounded process-wide cache; it repeats every 64 KiB.
fn expand(key: [u8; 32], iv: [u8; 16]) -> Arc<[u8]> {
    use aes::cipher::KeyInit;
    let cipher = aes::Aes256::new((&key).into());
    let digest = keystream_digest(&cipher, iv);
    {
        let mut cache = keystream_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pos) = cache.iter().position(|(d, _)| *d == digest) {
            let entry = cache.remove(pos);
            let stream = Arc::clone(&entry.1);
            cache.insert(0, entry);
            return stream;
        }
    }
    let built = expand_uncached(&cipher, iv);
    let mut cache = keystream_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(pos) = cache.iter().position(|(d, _)| *d == digest) {
        let entry = cache.remove(pos);
        let stream = Arc::clone(&entry.1);
        cache.insert(0, entry);
        return stream;
    }
    cache.insert(0, (digest, Arc::clone(&built)));
    if cache.len() > MAX_KEYSTREAM_CACHE_ENTRIES {
        cache.truncate(MAX_KEYSTREAM_CACHE_ENTRIES);
    }
    built
}

/// A keystream as ni-file applies it. Deliberately not `Debug`.
struct Key(Arc<[u8]>);

impl LibraryKey for Key {
    fn apply_at(&self, offset: u64, bytes: &mut [u8]) {
        repeat(&self.0, 0, offset, bytes);
    }
}

/// Repeating XOR keystream starting at `origin`: file byte `origin + n` is
/// XORed with `stream[n % stream.len()]`. Deliberately not `Debug`.
struct RepeatXor {
    stream: Arc<[u8]>,
    origin: u64,
}

impl kontra_ir::ByteTransform for RepeatXor {
    fn apply(&self, offset: u64, bytes: &mut [u8]) {
        repeat(&self.stream, self.origin, offset, bytes);
    }
}

/// Wraps a repeating 64 KiB Kontakt keystream starting at `origin` for streaming reads.
pub(crate) fn repeat_keystream(stream: Arc<[u8]>, origin: u64) -> kontra_ir::Keystream {
    kontra_ir::Keystream::new(Arc::new(RepeatXor { stream, origin }))
}

/// Repeating 16-byte NKS v0x0100 XOR cipher phased by absolute file offset:
/// file byte at `offset` is XORed with `key[offset % 16]`.
struct V100Xor {
    key: [u8; 16],
}

impl kontra_ir::ByteTransform for V100Xor {
    fn apply(&self, offset: u64, bytes: &mut [u8]) {
        for (i, b) in bytes.iter_mut().enumerate() {
            let idx = (offset.wrapping_add(i as u64) & 15) as usize;
            if let Some(&k) = self.key.get(idx) {
                *b ^= k;
            }
        }
    }
}

/// Wraps one of the 32 built-in NKS v0x0100 16-byte absolute-offset XOR keys
/// (`key_index` in `0..32`) for streaming sample/resource reads.
pub(crate) fn v100_keystream(key_index: u32) -> Option<kontra_ir::Keystream> {
    v100_keystream_at(key_index, 0)
}

/// Like [`v100_keystream`], phased relative to an archive starting at `origin`.
pub(crate) fn v100_keystream_at(key_index: u32, origin: u64) -> Option<kontra_ir::Keystream> {
    let mut key = *ni_file::nkr::NKS_V100_KEYS.get(usize::try_from(key_index).ok()?)?;
    key.rotate_right((origin & 15) as usize);
    Some(kontra_ir::Keystream::new(Arc::new(V100Xor { key })))
}

#[inline]
fn xor_slice(dst: &mut [u8], key: &[u8]) {
    let (dst_blocks, dst_rem) = dst.as_chunks_mut::<16>();
    let (key_blocks, key_rem) = key.as_chunks::<16>();
    for (d16, k16) in dst_blocks.iter_mut().zip(key_blocks) {
        *d16 = (u128::from_ne_bytes(*d16) ^ u128::from_ne_bytes(*k16)).to_ne_bytes();
    }
    let (dst_words, dst_tail) = dst_rem.as_chunks_mut::<8>();
    let (key_words, key_tail) = key_rem.as_chunks::<8>();
    for (d8, k8) in dst_words.iter_mut().zip(key_words) {
        *d8 = (u64::from_ne_bytes(*d8) ^ u64::from_ne_bytes(*k8)).to_ne_bytes();
    }
    for (b, &k) in dst_tail.iter_mut().zip(key_tail) {
        *b ^= k;
    }
}

fn repeat(stream: &[u8], origin: u64, at: u64, bytes: &mut [u8]) {
    let len = stream.len() as u64;
    if len == 0 {
        return;
    }
    // Whole runs of the key at a time using word-wide u64 chunks.
    let mut position = (at.wrapping_sub(origin) % len) as usize;
    let mut rest = bytes;
    while !rest.is_empty() {
        let key = stream.get(position..).unwrap_or_default();
        let n = key.len().min(rest.len());
        let (head, tail) = std::mem::take(&mut rest).split_at_mut(n);
        xor_slice(head, key.get(..n).unwrap_or_default());
        rest = tail;
        position = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keystream_matches_v1_and_repeats_every_64_kib() {
        let key = Key(expand([0; 32], [0; 16]));
        let mut bytes = vec![0; 65_568];
        key.apply(&mut bytes);
        assert_eq!(
            &bytes[..8],
            &[0xd2, 0x49, 0xf2, 0x9d, 0x7b, 0x04, 0x69, 0xed]
        );
        assert_eq!(&bytes[..32], &bytes[65_536..]);
    }

    #[test]
    fn a_field_needs_its_own_closing_tag_and_exact_length() {
        let hex = "ab".repeat(16);
        assert_eq!(
            field::<16>(format!("<HU> {hex}\n</HU>").as_bytes(), b"HU"),
            Some([0xab; 16])
        );
        assert_eq!(
            field::<16>(format!("<HU>{hex}</JDX>").as_bytes(), b"HU"),
            None
        );
        assert_eq!(
            field::<16>(format!("<HU>{hex}ab</HU>").as_bytes(), b"HU"),
            None
        );
    }

    #[test]
    fn finds_nicnt_even_when_nested_subfolder_has_samples_dir() {
        let root =
            std::env::temp_dir().join(format!("kontra-access-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sub = root.join("Instruments/4 Tonality");
        std::fs::create_dir_all(sub.join("Samples")).unwrap();
        let hex32 = "11".repeat(32);
        let hex16 = "22".repeat(16);
        std::fs::write(
            root.join("Lib.nicnt"),
            format!("<ProductHints><JDX>{hex32}</JDX><HU>{hex16}</HU></ProductHints>"),
        )
        .unwrap();
        let patch = sub.join("Patch.nki");
        std::fs::write(&patch, b"").unwrap();
        assert!(keystream(&patch).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn finds_nicnt_through_file_symlink_in_separate_scan_root() {
        let base =
            std::env::temp_dir().join(format!("kontra-access-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real_lib = base.join("RealLibrary");
        let scan_root = base.join("ScanRoot");
        std::fs::create_dir_all(real_lib.join("Instruments")).unwrap();
        std::fs::create_dir_all(&scan_root).unwrap();
        let hex32 = "aa".repeat(32);
        let hex16 = "bb".repeat(16);
        std::fs::write(
            real_lib.join("Real.nicnt"),
            format!("<ProductHints><JDX>{hex32}</JDX><HU>{hex16}</HU></ProductHints>"),
        )
        .unwrap();
        let real_patch = real_lib.join("Instruments/Patch.nki");
        std::fs::write(&real_patch, b"").unwrap();
        let alias = scan_root.join("Alias.nki");
        std::os::unix::fs::symlink(&real_patch, &alias).unwrap();

        assert!(keystream(&alias).is_ok());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn resolves_credentials_from_service_center_xml_and_wine_reg_when_nicnt_omits_keys() {
        let base =
            std::env::temp_dir().join(format!("kontra-access-keystore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let lib_sc = base.join("Libraries/BoughtSC");
        let lib_wine = base.join("Libraries/BoughtWine");
        let sc_dir = base.join("ServiceCenter");
        let wine_prefix = base.join("WinePrefix");
        std::fs::create_dir_all(lib_sc.join("Instruments")).unwrap();
        std::fs::create_dir_all(lib_wine.join("Instruments")).unwrap();
        std::fs::create_dir_all(&sc_dir).unwrap();
        std::fs::create_dir_all(&wine_prefix).unwrap();

        let jdx_sc = "12".repeat(32);
        let hu_sc = "34".repeat(16);
        let jdx_wine = "56".repeat(32);
        let hu_wine = "78".repeat(16);

        // .nicnt files intentionally omit <JDX>/<HU>, carrying only <SNPID>/<Name>.
        std::fs::write(
            lib_sc.join("BoughtSC.nicnt"),
            "<ProductHints><Product><SNPID>sc1</SNPID><Name>Bought SC</Name></Product></ProductHints>",
        )
        .unwrap();
        std::fs::write(
            lib_wine.join("BoughtWine.nicnt"),
            "<ProductHints><Product><SNPID>wn2</SNPID><Name>Bought Wine</Name></Product></ProductHints>",
        )
        .unwrap();
        let nki_sc = lib_sc.join("Instruments/Patch.nki");
        let nki_wine = lib_wine.join("Instruments/Patch.nki");
        std::fs::write(&nki_sc, b"").unwrap();
        std::fs::write(&nki_wine, b"").unwrap();

        // Local .nicnt-only scan fails because <JDX>/<HU> are absent.
        assert!(keystream_for(&nki_sc).is_err());
        assert!(keystream_for(&nki_wine).is_err());

        // 1. Service Center XML provides credentials via KeyStore + keystream_with_store.
        std::fs::write(
            sc_dir.join("Bought SC.xml"),
            format!(
                "<ProductHints><Product><SNPID>SC1</SNPID><Name>Bought SC</Name>\
                 <JDX>{jdx_sc}</JDX><HU>{hu_sc}</HU></Product></ProductHints>"
            ),
        )
        .unwrap();
        let store = KeyStore::from_config(&DiscoveryConfig {
            service_center_dirs: vec![sc_dir.clone()],
            ..DiscoveryConfig::default()
        });
        let stream_sc = keystream_with_store(&nki_sc, &store).expect("Service Center keystream");
        assert_eq!(stream_sc, expand([0x12; 32], [0x34; 16]));
        // Verify LibraryKey applies the exact XOR stream.
        let lib_key = Key(Arc::clone(&stream_sc));
        let mut payload = vec![0u8; 32];
        lib_key.apply_at(0, &mut payload);
        assert_eq!(&payload, &stream_sc[..32]);

        // 2. Wine system.reg provides credentials via configured root discovery.
        std::fs::write(
            wine_prefix.join("system.reg"),
            format!(
                "WINE REGISTRY Version 2\n\n\
                 [Software\\\\Native Instruments\\\\Bought Wine]\n\
                 \"SNPID\"=\"wn2\"\n\
                 \"JDX\"=\"{jdx_wine}\"\n\
                 \"HU\"=\"{hu_wine}\"\n"
            ),
        )
        .unwrap();
        let stream_wine =
            keystream_with_roots(&nki_wine, &[wine_prefix]).expect("Wine system.reg keystream");
        assert_eq!(stream_wine, expand([0x56; 32], [0x78; 16]));

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn cached_host_keystore_returns_stable_singleton_and_resolves_na2_installed_products_roots() {
        assert!(
            std::ptr::eq(host_keystore(), ni_file::access::cached_keystore()),
            "host KeyStore must share the process-wide cached KeyStore"
        );

        let base =
            std::env::temp_dir().join(format!("kontra-access-na2-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let lib_dir = base.join("Libraries/BoughtNA2");
        let na2_root = base.join("Shared/Native Instruments/installed_products");
        let sc_root = base.join("Shared/Service Center");
        std::fs::create_dir_all(lib_dir.join("Instruments")).unwrap();
        std::fs::create_dir_all(&na2_root).unwrap();
        std::fs::create_dir_all(&sc_root).unwrap();

        let patch = lib_dir.join("Instruments/Lead.nki");
        std::fs::write(&patch, b"").unwrap();
        std::fs::write(
            na2_root.join("Bought NA2.json"),
            format!(
                "{{\"ContentDir\": \"{}\"}}",
                lib_dir.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let jdx = "ab".repeat(32);
        let hu = "cd".repeat(16);
        std::fs::write(
            sc_root.join("Bought NA2.xml"),
            format!(
                "<ProductHints><Product><Name>Bought NA2</Name><JDX>{jdx}</JDX><HU>{hu}</HU></Product></ProductHints>"
            ),
        )
        .unwrap();

        let stream = keystream_with_roots(&patch, &[base.join("Shared")])
            .expect("NA2 installed_products ContentDir + Service Center XML should resolve");
        assert_eq!(stream, expand([0xab; 32], [0xcd; 16]));

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn keystream_and_roots_keystore_caches_reuse_allocations_and_invalidate_cleanly() {
        clear_caches();
        let a = expand([0x21; 32], [0x43; 16]);
        let b = expand([0x21; 32], [0x43; 16]);
        assert!(
            Arc::ptr_eq(&a, &b),
            "repeated expand() for identical credentials must return the cached Arc<[u8]>"
        );
        let c = expand([0x22; 32], [0x43; 16]);
        assert!(!Arc::ptr_eq(&a, &c));
        assert_ne!(&*a, &*c);

        let base =
            std::env::temp_dir().join(format!("kontra-access-cache-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let ks1 = keystore_for_roots(std::slice::from_ref(&base));
        let ks2 = keystore_for_roots(std::slice::from_ref(&base));
        assert!(
            Arc::ptr_eq(&ks1, &ks2),
            "repeated keystore_for_roots() must return the cached Arc<KeyStore>"
        );

        clear_caches();
        let ks3 = keystore_for_roots(std::slice::from_ref(&base));
        assert!(
            !Arc::ptr_eq(&ks1, &ks3),
            "clear_caches() must invalidate cached KeyStores"
        );
        let d = expand([0x21; 32], [0x43; 16]);
        assert!(!Arc::ptr_eq(&a, &d));
        assert_eq!(&*a, &*d);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn word_wide_repeat_xor_matches_bytewise_oracle_across_alignments_and_64kib_wraps() {
        fn bytewise_oracle(stream: &[u8], origin: u64, at: u64, bytes: &mut [u8]) {
            if stream.is_empty() {
                return;
            }
            let len = stream.len() as u64;
            for (i, b) in bytes.iter_mut().enumerate() {
                let pos = (at.wrapping_sub(origin).wrapping_add(i as u64) % len) as usize;
                *b ^= stream[pos];
            }
        }

        let stream = expand([0x9a; 32], [0x55; 16]);
        let origin = 137u64;
        let lengths = [
            0usize, 1, 2, 7, 8, 9, 15, 16, 31, 32, 33, 63, 64, 129, 1025, 65_535, 65_536, 65_537,
            131_079,
        ];
        let offsets = [
            origin,
            origin + 1,
            origin + 7,
            origin + 31,
            origin + 65_530,
            origin + 65_535,
            origin + 65_536,
            origin + 65_539,
        ];
        for &len in &lengths {
            let plain: Vec<u8> = (0..len)
                .map(|i| (i.wrapping_mul(29).wrapping_add(7)) as u8)
                .collect();
            for &at in &offsets {
                let mut expected = plain.clone();
                let mut actual = plain.clone();
                bytewise_oracle(&stream, origin, at, &mut expected);
                repeat(&stream, origin, at, &mut actual);
                assert_eq!(
                    actual, expected,
                    "repeat XOR mismatch at len={len}, at={at}"
                );
                // Symmetric roundtrip.
                repeat(&stream, origin, at, &mut actual);
                assert_eq!(actual, plain);
            }
        }
    }

    #[test]
    fn case_insensitive_bom_nicnt_and_missing_key_error_names_snpid_and_checked_stores() {
        let base =
            std::env::temp_dir().join(format!("kontra-access-bom-and-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let bom_lib = base.join("BomLib");
        let missing_lib = base.join("MissingLib");
        std::fs::create_dir_all(bom_lib.join("Instruments")).unwrap();
        std::fs::create_dir_all(missing_lib.join("Instruments")).unwrap();

        let jdx = "33".repeat(32);
        let hu = "44".repeat(16);
        std::fs::write(
            bom_lib.join("Bom.nicnt"),
            format!(
                "\u{FEFF}<ProductHints><name>BOM Library</name><snpid>b77</snpid><jdx>{jdx}</jdx><hu>{hu}</hu></ProductHints>"
            ),
        )
        .unwrap();
        let bom_info = read_nicnt(&bom_lib.join("Bom.nicnt")).expect("BOM + lowercase tags parse");
        assert_eq!(bom_info.snpid, "b77");
        assert_eq!(bom_info.name.as_deref(), Some("BOM Library"));
        assert_eq!(bom_info.keystream, Some(expand([0x33; 32], [0x44; 16])));

        std::fs::write(
            missing_lib.join("Keyless.nicnt"),
            "<ProductHints><Name>Unregistered Synth</Name><SNPID>z99</SNPID></ProductHints>",
        )
        .unwrap();
        let patch = missing_lib.join("Instruments/Lead.nki");
        std::fs::write(&patch, b"").unwrap();
        let err = keystream_with_roots(&patch, std::slice::from_ref(&base))
            .expect_err("keyless library must fail");
        assert!(err.contains("Unregistered Synth"), "err={err}");
        assert!(err.contains("SNPID=z99"), "err={err}");
        assert!(err.contains("ancestor .nicnt"), "err={err}");
        assert!(err.contains("1 configured search root(s)"), "err={err}");
        assert!(err.contains("host OS Native Access"), "err={err}");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn bench_repeat_xor_and_keystream_cache_speedup() {
        fn bytewise_repeat(stream: &[u8], origin: u64, at: u64, bytes: &mut [u8]) {
            let len = stream.len() as u64;
            if len == 0 {
                return;
            }
            let mut position = (at.wrapping_sub(origin) % len) as usize;
            let mut rest = bytes;
            while !rest.is_empty() {
                let key = stream.get(position..).unwrap_or_default();
                let n = key.len().min(rest.len());
                let (head, tail) = std::mem::take(&mut rest).split_at_mut(n);
                head.iter_mut().zip(key).for_each(|(b, k)| *b ^= k);
                rest = tail;
                position = 0;
            }
        }

        clear_caches();
        let key = std::hint::black_box([0x77; 32]);
        let iv = std::hint::black_box([0x88; 16]);
        let expand_iters: usize = if cfg!(debug_assertions) { 4 } else { 200 };

        let t_uncached = std::time::Instant::now();
        let mut last_uncached = None;
        for _ in 0..expand_iters {
            use aes::cipher::KeyInit;
            let cipher = aes::Aes256::new((&key).into());
            last_uncached = Some(std::hint::black_box(expand_uncached(&cipher, iv)));
        }
        let uncached_dt = t_uncached.elapsed();

        // Prime cache once, then time cache hits.
        let primed = expand(key, iv);
        let t_cached = std::time::Instant::now();
        let mut last_cached = None;
        for _ in 0..expand_iters {
            last_cached = Some(std::hint::black_box(expand(key, iv)));
        }
        let cached_dt = t_cached.elapsed();
        assert_eq!(last_uncached.as_deref(), last_cached.as_deref());
        assert!(Arc::ptr_eq(&primed, last_cached.as_ref().unwrap()));

        let buf_len: usize = if cfg!(debug_assertions) {
            64 * 1024
        } else {
            16 * 1024 * 1024
        };
        let xor_iters: usize = if cfg!(debug_assertions) { 1 } else { 8 };
        let init: Vec<u8> = (0..buf_len).map(|i| (i.wrapping_mul(17)) as u8).collect();
        let mut byte_buf = init.clone();
        let mut word_buf = init;

        // Warm both buffers so OS page faults don't skew timing.
        bytewise_repeat(&primed, 0, 13, std::hint::black_box(&mut byte_buf));
        repeat(&primed, 0, 13, std::hint::black_box(&mut word_buf));

        let t_byte = std::time::Instant::now();
        for _ in 0..xor_iters {
            bytewise_repeat(&primed, 0, 13, std::hint::black_box(&mut byte_buf));
        }
        let byte_dt = t_byte.elapsed();

        let t_word = std::time::Instant::now();
        for _ in 0..xor_iters {
            repeat(&primed, 0, 13, std::hint::black_box(&mut word_buf));
        }
        let word_dt = t_word.elapsed();

        assert_eq!(byte_buf, word_buf);
        let total_mb = (buf_len * xor_iters) as f64 / (1024.0 * 1024.0);
        eprintln!(
            "kontakt expand ({expand_iters}x): uncached={:.2}ms vs cached={:.3}ms speedup={:.1}x",
            uncached_dt.as_secs_f64() * 1e3,
            cached_dt.as_secs_f64() * 1e3,
            uncached_dt.as_secs_f64() / cached_dt.as_secs_f64().max(1e-9),
        );
        eprintln!(
            "kontakt repeat XOR ({total_mb:.1} MiB): bytewise={:.2}ms ({:.1} MiB/s) vs u64-chunked={:.2}ms ({:.1} MiB/s) speedup={:.2}x",
            byte_dt.as_secs_f64() * 1e3,
            total_mb / byte_dt.as_secs_f64().max(1e-9),
            word_dt.as_secs_f64() * 1e3,
            total_mb / word_dt.as_secs_f64().max(1e-9),
            byte_dt.as_secs_f64() / word_dt.as_secs_f64().max(1e-9),
        );
    }
}
