//! Ergonomic builders and sample deduplication for translating multisampler
//! formats into [`kontra_ir::Instrument`].

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use kontra_ir as ir;

use crate::Notes;
use crate::header::{AudioHeader, probe_region};

/// Probing function used by [`SamplePool`] to read audio headers.
pub type ProbeFn<'a> = Box<dyn Fn(&Path) -> io::Result<AudioHeader> + 'a>;

type RegionProbe<'a> = dyn Fn(&Path, u64, Option<u64>) -> io::Result<AudioHeader> + 'a;

macro_rules! builder_methods {
    ($inner:ident; $($item:tt)*) => {
        builder_methods!(@each $inner; $($item)*);
    };
    (@each $inner:ident;) => {};
    (@each $inner:ident; set $fn:ident($arg:ident : $ty:ty) => $field:ident; $($rest:tt)*) => {
        #[must_use]
        pub fn $fn(mut self, $arg: $ty) -> Self {
            self.$inner.$field = $arg;
            self
        }
        builder_methods!(@each $inner; $($rest)*);
    };
    (@each $inner:ident; set_map $fn:ident($arg:ident : $ty:ty) => $field:ident = $expr:expr; $($rest:tt)*) => {
        #[must_use]
        pub fn $fn(mut self, $arg: $ty) -> Self {
            self.$inner.$field = $expr;
            self
        }
        builder_methods!(@each $inner; $($rest)*);
    };
    (@each $inner:ident; push $fn:ident($arg:ident : $ty:ty) => $field:ident; $($rest:tt)*) => {
        #[must_use]
        pub fn $fn(mut self, $arg: $ty) -> Self {
            self.$inner.$field.push($arg);
            self
        }
        builder_methods!(@each $inner; $($rest)*);
    };
    (@each $inner:ident; push_into $fn:ident($arg:ident : $ty:ty) => $field:ident; $($rest:tt)*) => {
        #[must_use]
        pub fn $fn(mut self, $arg: impl Into<$ty>) -> Self {
            self.$inner.$field.push($arg.into());
            self
        }
        builder_methods!(@each $inner; $($rest)*);
    };
    (@each $inner:ident; push_some $fn:ident($arg:ident : $ty:ty) => $field:ident; $($rest:tt)*) => {
        #[must_use]
        pub fn $fn(mut self, $arg: $ty) -> Self {
            self.$inner.$field.push(Some($arg));
            self
        }
        builder_methods!(@each $inner; $($rest)*);
    };
    (@each $inner:ident; push_idx $fn:ident($arg:ident : $ty:ty) => $field:ident; $($rest:tt)*) => {
        pub fn $fn(&mut self, $arg: $ty) -> usize {
            let idx = self.$inner.$field.len();
            self.$inner.$field.push($arg);
            idx
        }
        builder_methods!(@each $inner; $($rest)*);
    };
    (@each $inner:ident; push_idx_into $fn:ident($arg:ident : $ty:ty) => $field:ident; $($rest:tt)*) => {
        pub fn $fn(&mut self, $arg: impl Into<$ty>) -> usize {
            let idx = self.$inner.$field.len();
            self.$inner.$field.push($arg.into());
            idx
        }
        builder_methods!(@each $inner; $($rest)*);
    };
}

/// Deduplicates sample references by `(path, offset, length)` and probes each
/// unique region once, caching both success and failure.
pub struct SamplePool<'a> {
    samples: Vec<ir::Sample>,
    headers: Vec<Option<AudioHeader>>,
    index: HashMap<(PathBuf, u64, Option<u64>), usize>,
    /// Per-directory lowercase entry cache for case-insensitive fallback on Unix,
    /// avoiding repeated `read_dir` calls across large multisample patches.
    dir_cache: HashMap<PathBuf, HashMap<String, OsString>>,
    probe: Box<RegionProbe<'a>>,
}

impl Default for SamplePool<'static> {
    fn default() -> Self {
        Self::new()
    }
}

impl SamplePool<'static> {
    /// Creates a pool that probes audio headers directly from disk including bounded regions.
    #[must_use]
    pub fn new() -> Self {
        Self::with_region_prober(probe_region)
    }
}

impl<'a> SamplePool<'a> {
    /// Creates a pool using a custom whole-file prober. Slices are probed from disk.
    #[must_use]
    pub fn with_prober<F>(probe: F) -> Self
    where
        F: Fn(&Path) -> io::Result<AudioHeader> + 'a,
    {
        Self::with_region_prober(move |path, offset, len| {
            if offset == 0 && len.is_none() {
                probe(path)
            } else {
                probe_region(path, offset, len)
            }
        })
    }

    /// Creates a pool using a custom prober for whole files and bounded regions.
    #[must_use]
    pub fn with_region_prober<F>(probe: F) -> Self
    where
        F: Fn(&Path, u64, Option<u64>) -> io::Result<AudioHeader> + 'a,
    {
        Self {
            samples: Vec::new(),
            headers: Vec::new(),
            index: HashMap::new(),
            dir_cache: HashMap::new(),
            probe: Box::new(probe),
        }
    }

    /// Registers a whole sample file, deduplicating by resolved path and probing its header once.
    pub fn add(
        &mut self,
        name: impl Into<String>,
        path: &Path,
        notes: &mut Notes,
    ) -> (usize, Option<&AudioHeader>) {
        self.add_slice(name, path, 0, None, notes)
    }

    /// Resolves `path` case-insensitively segment by segment from the deepest
    /// existing ancestor directory, caching each directory's listing in O(1).
    fn resolve_case_insensitive(&mut self, path: &Path) -> Option<PathBuf> {
        if let Some(found) = self.resolve_case_insensitive_raw(path) {
            return Some(found);
        }
        let clean = crate::paths::lexical_clean(path);
        if clean != path {
            return self.resolve_case_insensitive_raw(&clean);
        }
        None
    }

    fn resolve_case_insensitive_raw(&mut self, path: &Path) -> Option<PathBuf> {
        let mut cur = path;
        let mut missing = Vec::new();
        while !cur.is_dir() {
            let name = cur.file_name()?;
            missing.push(name);
            cur = cur.parent()?;
            if cur.as_os_str().is_empty() {
                break;
            }
        }
        if missing.is_empty() {
            return None;
        }
        let mut resolved = cur.to_path_buf();
        for part in missing.into_iter().rev() {
            let want = part.to_string_lossy().to_ascii_lowercase();
            let read_at = if resolved.as_os_str().is_empty() {
                Path::new(".")
            } else {
                resolved.as_path()
            };
            let entries = self
                .dir_cache
                .entry(read_at.to_path_buf())
                .or_insert_with(|| {
                    let mut map: HashMap<String, OsString> = HashMap::new();
                    if let Ok(rd) = std::fs::read_dir(read_at) {
                        for entry in rd.flatten() {
                            let file_name = entry.file_name();
                            let lower = file_name.to_string_lossy().to_ascii_lowercase();
                            map.entry(lower)
                                .and_modify(|existing| {
                                    if file_name < *existing {
                                        *existing = file_name.clone();
                                    }
                                })
                                .or_insert(file_name);
                        }
                    }
                    map
                });
            let actual = entries.get(&want)?;
            resolved.push(actual);
        }
        (resolved != path).then_some(resolved)
    }

    /// Registers a sample slice `(path, offset, len)` with automatic deduplication.
    pub fn add_slice(
        &mut self,
        name: impl Into<String>,
        path: &Path,
        offset: u64,
        len: Option<u64>,
        notes: &mut Notes,
    ) -> (usize, Option<&AudioHeader>) {
        let mut file = crate::moved(path);
        let key = (file.clone(), offset, len);
        if let Some(&idx) = self.index.get(&key) {
            return (idx, self.header(idx));
        }

        let mut alias_key: Option<(PathBuf, u64, Option<u64>)> = None;
        let (channels, rate, frames, header) = match (self.probe)(&file, offset, len) {
            Ok(hdr) => (
                u8::try_from(hdr.channels).unwrap_or(0),
                hdr.sample_rate,
                hdr.frames,
                Some(hdr),
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Some(resolved) = self.resolve_case_insensitive(&file) {
                    let resolved_key = (resolved.clone(), offset, len);
                    if let Some(&idx) = self.index.get(&resolved_key) {
                        self.index.insert(key, idx);
                        return (idx, self.header(idx));
                    }
                    match (self.probe)(&resolved, offset, len) {
                        Ok(hdr) => {
                            file = resolved;
                            alias_key = Some(resolved_key);
                            (
                                u8::try_from(hdr.channels).unwrap_or(0),
                                hdr.sample_rate,
                                hdr.frames,
                                Some(hdr),
                            )
                        }
                        Err(e2) if e2.kind() == io::ErrorKind::NotFound => {
                            notes.add_missing(&file);
                            (0, 0, 0, None)
                        }
                        Err(e2) => {
                            notes.add(
                                ir::Impact::Broken,
                                "sample file",
                                format!("{}: {e2}", resolved.display()),
                            );
                            (0, 0, 0, None)
                        }
                    }
                } else {
                    notes.add_missing(&file);
                    (0, 0, 0, None)
                }
            }
            Err(e) => {
                notes.add(
                    ir::Impact::Broken,
                    "sample file",
                    format!("{}: {e}", file.display()),
                );
                (0, 0, 0, None)
            }
        };

        let idx = self.samples.len();
        self.samples.push(ir::Sample {
            name: name.into(),
            file,
            offset,
            len,
            channels,
            frames,
            rate,
            keystream: None,
            raw: None,
        });
        self.headers.push(header);
        self.index.insert(key, idx);
        if let Some(resolved_key) = alias_key {
            self.index.insert(resolved_key, idx);
        }
        (idx, self.header(idx))
    }

    /// Returns the declared frame count for sample `index`, or 0 if out of range.
    #[must_use]
    pub fn frames(&self, index: usize) -> u64 {
        self.samples.get(index).map_or(0, |s| s.frames)
    }

    /// Returns the probed header for sample `index`, if probing succeeded.
    #[must_use]
    pub fn header(&self, index: usize) -> Option<&AudioHeader> {
        self.headers.get(index).and_then(Option::as_ref)
    }

    /// Returns all registered samples so far.
    #[must_use]
    pub fn samples(&self) -> &[ir::Sample] {
        &self.samples
    }

    /// Consumes the pool and returns the deduplicated sample table.
    #[must_use]
    pub fn into_samples(self) -> Vec<ir::Sample> {
        self.samples
    }

    /// Number of unique samples in the pool.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Whether no samples have been registered yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

/// Fluent builder for an [`ir::Zone`] with sensible sampler defaults.
#[derive(Clone, Debug)]
pub struct ZoneBuilder {
    zone: ir::Zone,
}

impl ZoneBuilder {
    /// Starts a zone playing `sample` over `0..frames` across all keys (`0..=127`),
    /// velocities (`1..=127`), root `60` (C4), unity gain, centered pan, and no detune.
    #[must_use]
    pub fn new(sample: usize, frames: u64) -> Self {
        Self {
            zone: ir::Zone {
                id: 0,
                sample,
                keys: 0..=127,
                velocities: 1..=127,
                velocity_fade: (0, 0),
                key_fade: (0, 0),
                crossfades: Vec::new(),
                root: 60,
                tune: 0.0,
                volume_db: 0.0,
                pan: 0.0,
                start: 0,
                end: frames,
                start_mod: 0,
                loops: Vec::new(),
                one_shot: false,
                reverse: false,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            },
        }
    }

    builder_methods! { zone;
        set keys(keys: RangeInclusive<u8>) => keys;
        set velocities(velocities: RangeInclusive<u8>) => velocities;
        set key_fade(fade: (u8, u8)) => key_fade;
        set velocity_fade(fade: (u8, u8)) => velocity_fade;
        push crossfade(crossfade: ir::Crossfade) => crossfades;
        set root(root: u8) => root;
        set gain_db(db: f32) => volume_db;
        set_map pan(pan: f32) => pan = pan.clamp(-1.0, 1.0);
        set tune(semitones: f64) => tune;
        push add_loop(loop_def: ir::Loop) => loops;
        set loops(loops: Vec<ir::Loop>) => loops;
        set reverse(reverse: bool) => reverse;
        set slot(slot: u16) => slot;
        set id(id: u32) => id;
    }

    #[must_use]
    pub fn key(mut self, key: u8) -> Self {
        self.zone.keys = key..=key;
        self.zone.root = key;
        self
    }

    #[must_use]
    pub fn range(mut self, start: u64, end: u64) -> Self {
        self.zone.start = start.min(end);
        self.zone.end = end;
        self
    }

    #[must_use]
    pub fn build(self) -> ir::Zone {
        self.zone
    }
}

impl From<ZoneBuilder> for ir::Zone {
    fn from(builder: ZoneBuilder) -> Self {
        builder.build()
    }
}

/// Fluent builder for an [`ir::Group`] with sensible sampler defaults.
#[derive(Clone, Debug)]
pub struct GroupBuilder {
    group: ir::Group,
}

impl GroupBuilder {
    /// Starts a group with unity gain, centered pan, chromatic keytracking (`1.0`),
    /// and [`ir::Envelope::GATE`].
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            group: ir::Group {
                name: name.into(),
                ..ir::Group::DEFAULT
            },
        }
    }

    builder_methods! { group;
        set gain_db(db: f32) => volume_db;
        set_map pan(pan: f32) => pan = pan.clamp(-1.0, 1.0);
        set tune(semitones: f64) => tune;
        set keytrack(ratio: f64) => keytrack;
        set envelope(envelope: ir::Envelope) => envelope;
        set trigger(trigger: ir::Trigger) => trigger;
        set one_shot(one_shot: bool) => one_shot;
        set polyphony(voices: Option<u16>) => polyphony;
        set voice_group(voice_group: Option<usize>) => voice_group;
        set off_by(off_by: Vec<usize>) => off_by;
        push_some add_insert(effect: ir::Effect) => inserts;
        push add_mod(m: ir::Mod) => mods;
        push add_lfo(lfo: ir::Lfo) => lfos;
        push add_envelope(envelope: ir::Breakpoints) => envelopes;
        push_into add_zone(zone: ir::Zone) => zones;
    }

    #[must_use]
    pub fn adsr(mut self, attack: f32, decay: f32, sustain: f32, release: f32) -> Self {
        self.group.envelope.attack = attack.max(0.0);
        self.group.envelope.decay = decay.max(0.0);
        self.group.envelope.sustain = sustain.clamp(0.0, 1.0);
        self.group.envelope.release = release.max(0.0);
        self
    }

    /// Adds a standard linear velocity-to-volume modulation route (`amount` in `-1.0..=1.0`).
    #[must_use]
    pub fn with_velocity_tracking(self, amount: f32) -> Self {
        self.with_velocity_tracking_curve(amount, ir::Curve::Depth { power: 1 })
    }

    /// Adds a velocity-to-volume modulation route using a specific [`ir::Curve`].
    #[must_use]
    pub fn with_velocity_tracking_curve(mut self, amount: f32, curve: ir::Curve) -> Self {
        let intensity = amount.clamp(-1.0, 1.0);
        if intensity != 0.0 {
            self.group.mods.push(ir::Mod {
                name: "velocity".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, intensity)
                    .law(ir::RouteLaw::Gain(curve)),
            });
        }
        self
    }

    #[must_use]
    pub fn add_start_rule(mut self, join: ir::Join, rule: ir::StartRule) -> Self {
        self.group.start.push((join, rule));
        self
    }

    #[must_use]
    pub fn build(self) -> ir::Group {
        self.group
    }
}

impl From<GroupBuilder> for ir::Group {
    fn from(builder: GroupBuilder) -> Self {
        builder.build()
    }
}

/// Fluent builder for an [`ir::Instrument`] without vendor-specific boilerplate.
#[derive(Clone, Debug)]
pub struct InstrumentBuilder {
    instrument: ir::Instrument,
}

impl InstrumentBuilder {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            instrument: ir::Instrument {
                name: name.into(),
                ..ir::Instrument::DEFAULT
            },
        }
    }

    builder_methods! { instrument;
        set voices(voices: u16) => voices;
        push add_sample(sample: ir::Sample) => samples;
        push_idx push_sample(sample: ir::Sample) => samples;
        set samples(samples: Vec<ir::Sample>) => samples;
        push_into add_group(group: ir::Group) => groups;
        push_idx_into push_group(group: ir::Group) => groups;
        push add_voice_group(vg: ir::VoiceGroup) => voice_groups;
        push_idx push_voice_group(vg: ir::VoiceGroup) => voice_groups;
        push_some add_insert(effect: ir::Effect) => inserts;
        push_some add_main(effect: ir::Effect) => main;
        set output(output: ir::Output) => output;
    }

    #[must_use]
    pub fn source_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.instrument.source_path = Some(path.into());
        self
    }

    /// Appends a zone to the last group, creating a default group if none exist yet.
    #[must_use]
    pub fn add_zone(mut self, zone: impl Into<ir::Zone>) -> Self {
        if self.instrument.groups.is_empty() {
            self.instrument.groups.push(ir::Group::DEFAULT);
        }
        if let Some(group) = self.instrument.groups.last_mut() {
            group.zones.push(zone.into());
        }
        self
    }

    /// Returns a mutable slice of the groups added so far (e.g. for attaching modulators).
    pub fn groups_mut(&mut self) -> &mut [ir::Group] {
        &mut self.instrument.groups
    }

    /// Returns a mutable reference to the instrument-level insert slots.
    pub fn inserts_mut(&mut self) -> &mut Vec<Option<ir::Effect>> {
        &mut self.instrument.inserts
    }

    #[must_use]
    pub fn build(mut self, notes: Notes) -> ir::Instrument {
        self.instrument.diagnostics = notes.finish();
        self.instrument
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::header::AudioLoop;

    #[test]
    fn sample_pool_deduplicates_and_probes_once() {
        let calls = Cell::new(0usize);
        let mut pool = SamplePool::with_prober(|path| {
            calls.set(calls.get() + 1);
            if path.ends_with("missing.wav") {
                return Err(io::Error::new(io::ErrorKind::NotFound, "gone"));
            }
            Ok(AudioHeader {
                sample_rate: 48_000,
                channels: 2,
                frames: 4096,
                loops: vec![AudioLoop {
                    start: 100,
                    end: 500,
                    count: 0,
                    ping_pong: false,
                }],
            })
        });
        let mut notes = Notes::default();
        let (idx0, hdr0) = pool.add("a.wav", Path::new("/lib/a.wav"), &mut notes);
        let frames0 = hdr0.map(|h| h.frames);
        let (idx1, _) = pool.add("a.wav", Path::new("/lib/a.wav"), &mut notes);
        let (idx2, hdr2) = pool.add("missing.wav", Path::new("/lib/missing.wav"), &mut notes);

        assert_eq!(idx0, 0);
        assert_eq!(idx1, 0);
        assert_eq!(idx2, 1);
        assert_eq!(frames0, Some(4096));
        assert!(hdr2.is_none());
        assert_eq!(calls.get(), 2, "a.wav should be probed only once");
        assert_eq!(pool.len(), 2);
        let diags = notes.finish();
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].impact, ir::Impact::Broken);
    }

    #[test]
    fn instrument_builder_constructs_clean_ir() {
        let mut pool = SamplePool::with_prober(|_| {
            Ok(AudioHeader {
                sample_rate: 44_100,
                channels: 1,
                frames: 10_000,
                loops: Vec::new(),
            })
        });
        let mut notes = Notes::default();
        let (sample_idx, hdr) = pool.add("piano_c4.wav", Path::new("piano_c4.wav"), &mut notes);
        let frames = hdr.map_or(0, |h| h.frames);

        let inst = InstrumentBuilder::new("Warm Piano")
            .source_path("warm_piano.dspreset")
            .voices(32)
            .samples(pool.into_samples())
            .add_group(
                GroupBuilder::new("Main")
                    .gain_db(-3.0)
                    .pan(0.1)
                    .adsr(0.01, 0.2, 0.8, 0.5)
                    .with_velocity_tracking(0.75)
                    .add_zone(ZoneBuilder::new(sample_idx, frames).keys(48..=72).root(60)),
            )
            .build(notes);

        assert_eq!(inst.name, "Warm Piano");
        assert_eq!(inst.source_path, Some(PathBuf::from("warm_piano.dspreset")));
        assert_eq!(inst.voices, 32);
        assert_eq!(inst.samples.len(), 1);
        assert_eq!(inst.groups.len(), 1);
        assert_eq!(inst.groups[0].name, "Main");
        assert_eq!(inst.groups[0].mods.len(), 1);
        assert_eq!(inst.groups[0].zones.len(), 1);
        assert_eq!(inst.groups[0].zones[0].keys, 48..=72);
        assert_eq!(inst.groups[0].zones[0].velocities, 1..=127);
        assert_eq!(inst.groups[0].zones[0].end, 10_000);
        assert!(inst.diagnostics.is_empty());
    }

    #[test]
    fn instrument_builder_add_zone_auto_creates_default_group() {
        let inst = InstrumentBuilder::new("OneShot")
            .add_zone(ZoneBuilder::new(0, 500).key(36))
            .build(Notes::default());

        assert_eq!(inst.groups.len(), 1);
        assert_eq!(inst.groups[0].zones.len(), 1);
        assert_eq!(inst.groups[0].zones[0].keys, 36..=36);
        assert_eq!(inst.groups[0].zones[0].root, 36);
    }

    #[test]
    fn sample_pool_resolves_case_insensitive_filename_and_subdirs_with_caching() {
        let root =
            std::env::temp_dir().join(format!("kontra-format-builder-ci-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let actual_dir = root.join("cimbasso samples").join("sub dir");
        std::fs::create_dir_all(&actual_dir).unwrap();
        let actual_a = actual_dir.join("xfcimbasso-02.flac");
        let actual_b = actual_dir.join("xfcimbasso-03.flac");
        std::fs::write(&actual_a, b"stub-a").unwrap();
        std::fs::write(&actual_b, b"stub-b").unwrap();

        let probes = std::cell::Cell::new(0usize);
        let mut pool = SamplePool::with_prober(|p| {
            probes.set(probes.get() + 1);
            if p.is_file() {
                Ok(AudioHeader {
                    sample_rate: 48_000,
                    channels: 2,
                    frames: 2048,
                    loops: Vec::new(),
                })
            } else {
                Err(io::Error::new(io::ErrorKind::NotFound, "missing"))
            }
        });
        let mut notes = Notes::default();

        // Mixed-case parent directories AND mixed-case filename resolve to actual path.
        let wrong_a1 = root
            .join("Cimbasso Samples")
            .join("SUB DIR")
            .join("XFcimbasso-02.flac");
        let (idx_a1, hdr_a1) = pool.add("a1", &wrong_a1, &mut notes);
        assert_eq!(hdr_a1.map(|h| h.frames), Some(2048));
        assert_eq!(pool.samples()[idx_a1].file, actual_a);

        // Another mixed-case spelling of the same file deduplicates without re-probing.
        let wrong_a2 = root
            .join("CIMBASSO SAMPLES")
            .join("Sub Dir")
            .join("XFCIMBASSO-02.FLAC");
        let probes_before_alias = probes.get();
        let (idx_a2, hdr_a2) = pool.add("a2", &wrong_a2, &mut notes);
        assert_eq!(idx_a2, idx_a1);
        assert_eq!(hdr_a2.map(|h| h.frames), Some(2048));
        assert_eq!(
            probes.get(),
            probes_before_alias + 1,
            "alias miss probes once then deduplicates against resolved sample"
        );

        // Second file in the same directory reuses the cached directory listing.
        let wrong_b = root
            .join("Cimbasso Samples")
            .join("Sub Dir")
            .join("XFcimbasso-03.FLAC");
        let (idx_b, hdr_b) = pool.add("b", &wrong_b, &mut notes);
        assert_ne!(idx_b, idx_a1);
        assert_eq!(hdr_b.map(|h| h.frames), Some(2048));
        assert_eq!(pool.samples()[idx_b].file, actual_b);
        assert_eq!(pool.len(), 2);
        assert!(
            pool.dir_cache.contains_key(&actual_dir),
            "resolved directory must be cached for O(1) subsequent lookups"
        );
        assert!(
            notes.finish().is_empty(),
            "case-insensitive resolution must not emit missing diagnostics"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
