//! Convolution responses: the record names a file in the instrument's
//! other-files table, and how Kontakt's wrapper prepares it (reverse, Auto
//! Gain, predelay).

use std::collections::HashMap;

use kontra_ir as ir;
use ni_file::kontakt::KontaktChunks;
use ni_file::kontakt::objects::{EffectParameters, EffectValue, FNTableImpl, FileNameListPreK51};

use std::path::Path;

use crate::resources::Resources;
use crate::samples::Resolver;
use kontra_format::Notes;

/// The instrument's sample and other-files tables, read once: a large
/// library's table holds about 100k names.
pub(crate) fn file_tables(chunks: &KontaktChunks) -> Option<Result<Tables, ni_file::Error>> {
    if let Some(c) = chunks.find_first(0x4b) {
        return Some(FNTableImpl::try_from(c).map(|t| (t.sample_filetable, t.other_filetable)));
    }
    let c = chunks.find_first(0x3d)?;
    Some(FileNameListPreK51::try_from(c).map(|t| (t.sample_filetable, t.other_filetable)))
}

/// Sample names and other files, by id.
pub(crate) type Tables = (HashMap<u32, String>, HashMap<u32, String>);

/// Audibility state of a Convolution slot used to classify failure severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConvolutionState {
    Active,
    Bypassed,
    Silent,
}

impl ConvolutionState {
    const fn impact(self) -> ir::Impact {
        match self {
            Self::Active => ir::Impact::Audible,
            Self::Bypassed | Self::Silent => ir::Impact::Cosmetic,
        }
    }

    const fn tag(self) -> &'static str {
        match self {
            Self::Active => "",
            Self::Bypassed => " (bypassed)",
            Self::Silent => " (silent)",
        }
    }
}

fn leaf_name(raw: &str) -> &str {
    raw.rsplit(['/', '\\', '|'])
        .find(|part| !part.is_empty())
        .unwrap_or(raw)
}

pub(crate) struct Impulses<'a> {
    files: HashMap<u32, String>,
    resolver: &'a mut Resolver,
    /// The library's resource containers, opened on the first miss.
    resources: Option<Resources>,
    path: &'a Path,
    preferred: Option<String>,
    pub(crate) out: Vec<ir::Impulse>,
    /// The responses' files, appended to the instrument's samples.
    pub(crate) samples: Vec<ir::Sample>,
    /// The records read now are a snapshot's ([`Self::file`]).
    pub(crate) snapshot: bool,
    pub(crate) snapshot_files: Option<HashMap<u32, String>>,
}

impl<'a> Impulses<'a> {
    /// `files`: the instrument's other-files table ([`file_tables`]);
    /// `resources`: the library's containers if the scripts opened them.
    pub(crate) fn new(
        files: HashMap<u32, String>,
        resolver: &'a mut Resolver,
        path: &'a Path,
        resources: Option<Resources>,
        preferred: Option<String>,
    ) -> Self {
        for (path, file, index) in resources.iter().flat_map(Resources::opened) {
            resolver.adopt(path, file, index);
        }
        Self {
            files,
            resolver,
            resources,
            path,
            preferred,
            out: Vec::new(),
            samples: Vec::new(),
            snapshot: false,
            snapshot_files: None,
        }
    }

    /// The Convolution (0x16) record's response, prepared, as an index into
    /// [`Self::out`]. Field order: v2 sampler-kontakt effects/mod.rs (reader
    /// 0x16): S.Rate, block, predelay, early and late size/low/high, crossover,
    /// five flags (reverse, Auto Gain, preserve length, latency bypass,
    /// envelope), two curves, the file index.
    pub(crate) fn convolution(
        &mut self,
        version: u16,
        public: &[u8],
        at: &str,
        state: ConvolutionState,
        notes: &mut Notes,
    ) -> Option<u16> {
        let impact = state.impact();
        let tag = state.tag();
        let fields = match EffectParameters::read(0x16, version, public) {
            Ok(Some(params)) => params.fields,
            Ok(None) => {
                notes.add(
                    impact,
                    "convolution parameters unsupported",
                    format!("{at}{tag}: unsupported version 0x{version:x}"),
                );
                return None;
            }
            Err(e) => {
                notes.add(
                    impact,
                    "convolution parameters unreadable",
                    format!("{at}{tag}: v0x{version:x}: {e}"),
                );
                return None;
            }
        };
        let float = |n: usize| match fields.get(n).map(|f| &f.value) {
            Some(EffectValue::Float(v)) => Some(*v).filter(|v| v.is_finite()),
            _ => None,
        };
        let flag = |n: usize| matches!(fields.get(n).map(|f| &f.value), Some(EffectValue::Byte(b)) if *b != 0);
        let index = match fields.last().map(|f| &f.value) {
            Some(EffectValue::Integer(i)) => match u32::try_from(*i) {
                Ok(index) => index,
                Err(_) => {
                    notes.add(
                        impact,
                        "convolution without impulse response",
                        format!("{at}{tag}: no impulse response assigned (file index {i})"),
                    );
                    return None;
                }
            },
            _ => {
                notes.add(
                    impact,
                    "convolution parameters unreadable",
                    format!("{at}{tag}: missing impulse response file index"),
                );
                return None;
            }
        };
        let Some(name) = self.file(index) else {
            notes.add(
                impact,
                "missing impulse response table entry",
                format!("{at}{tag}: other-file index {index} not found"),
            );
            return None;
        };
        // The size setter [ref] keeps only sizes in 0.5..=1.5.
        let size = |n: usize| float(n).filter(|s| (0.5..=1.5).contains(s)).unwrap_or(1.0);
        // S.Rate runs the wet path at rate/d between a resampler pair
        //. Auto (d < 0) with Preserve Length keeps
        // the response's length and picks the largest d of 1, 1.5 .. 8 that
        // keeps rate/d at or above the response's own rate: it drops only what
        // the response cannot hold, so the full-rate convolution here is the
        // same signal. Every corpus use (366 instruments) is that one.
        let auto_kept = float(0).is_some_and(|d| d < 0.0) && flag(12);
        let rate_divisor = float(0).filter(|&d| d > 1.0).unwrap_or(1.0);
        if let Some(d) = float(0).filter(|d| *d < 0.0 && !auto_kept) {
            let what = format!("{at}{tag}: 1/{d}, preserve length {}", flag(12));
            notes.add(impact, "impulse response S.Rate", what);
        }
        let mut lost = |feature: &str| notes.add(impact, feature, format!("{at}{tag}"));
        let cut = |low: usize, high: usize| {
            [
                float(low).unwrap_or(0.0),
                float(high).unwrap_or(f32::INFINITY),
            ]
        };
        let (early, late) = (cut(4, 5), cut(7, 8));
        // A negative crossover keeps CConvolver's own split ([ref],
        // run on every response it loads): left as None, the engine finds it.
        // Non-negative crossover carries the explicit ER/LR boundary into both
        // `cuts.crossover` and `Impulse::er_lr_boundary`.
        let raw_crossover = float(9);
        if early != late && raw_crossover.is_none() {
            lost("impulse response early/late crossover");
        }
        let crossover = raw_crossover
            .filter(|x| *x >= 0.0)
            .map(|x| x.clamp(0.0, 1.0));
        // Library defaults: 20 Hz and 20 kHz (Una Corda stores 19999.992).
        let open = |[low, high]: [f32; 2]| low <= 20.0 && high >= 19_999.0;
        let cuts = (!(open(early) && open(late))).then_some(ir::ImpulseCuts {
            early,
            late,
            crossover,
        });
        let envelope = if flag(14) {
            let knots = read_envelope_curves(public).map(|(x, db)| pack_envelope_knots(&x, &db));
            if knots.is_none() {
                lost("impulse response envelope");
            }
            knots
        } else {
            None
        };
        let sample = match self.sample(name) {
            Ok(sample) => sample,
            Err((name, e)) => {
                notes.add(
                    impact,
                    "missing impulse response",
                    format!("{at}{tag}: {}: {e}", leaf_name(&name)),
                );
                return None;
            }
        };
        self.out.push(ir::Impulse {
            sample,
            reverse: flag(10),
            normalize: flag(11).then_some(crate::laws::AUTO_GAIN),
            predelay_ms: float(2).unwrap_or(0.0).max(0.0),
            cuts,
            envelope,
            mix: None,
            // Kontakt stretches with zplane's Élastique ([ref],
            // offline into the response); ours overlap-adds grains.
            size: [size(3), size(6)],
            length: 1.0,
            window_whole: false,
            rate_divisor,
            er_lr_boundary: crossover,
        });
        match u16::try_from(self.out.len() - 1) {
            Ok(idx) => Some(idx),
            Err(_) => {
                notes.add(
                    impact,
                    "convolution impulse limit exceeded",
                    format!(
                        "{at}{tag}: impulse index {} exceeds u16",
                        self.out.len() - 1
                    ),
                );
                None
            }
        }
    }

    /// Snapshot indices refer to the snapshot’s own table. Without one, its
    /// records count the base's other files without the instrument's own
    /// (entry 0 of ANALOG STRINGS' and Una Corda's tables): every snapshot
    /// of both names index `n − 1` where the base record names `n`, and
    /// read as the base's, index 0 is the `.nki` itself.
    fn file(&self, index: u32) -> Option<String> {
        if !self.snapshot {
            return self.files.get(&index).cloned();
        }
        if let Some(files) = &self.snapshot_files {
            return files.get(&index).cloned();
        }
        let own = self.path.file_name().map(|n| n.to_string_lossy());
        let mut others: Vec<_> = (self.files.iter())
            .filter(|(_, name)| own.as_deref() != Some(name.as_str()))
            .collect();
        others.sort_unstable_by_key(|(id, _)| **id);
        others
            .get(usize::try_from(index).ok()?)
            .map(|(_, n)| (*n).clone())
    }

    /// The response file `name` as an index into [`Self::samples`], added
    /// on first use: from the resolver, else the library's resources.
    fn sample(&mut self, name: String) -> Result<usize, (String, String)> {
        if let Some(found) = self.samples.iter().position(|s| s.name == name) {
            return Ok(found);
        }
        let found = self.resolver.resolve(&name).and_then(|l| match l {
            Some(l) => Ok(l),
            // A container's own resources (`.nicnt`): the name after `Resources/`.
            None => {
                let norm = kontra_format::paths::normalize_separators(&name);
                let inner = resources_relative(&norm);
                let resources = self.resources();
                if let Some(found) = resources.locate(inner) {
                    return Ok(found);
                }
                let archives: Vec<_> = resources
                    .archives()
                    .map(|a| format!("{}/Resources/{inner}", a.display()))
                    .collect();
                archives
                    .iter()
                    .find_map(|member| self.resolver.resolve(member).ok().flatten())
                    .ok_or_else(|| "not found".to_string())
            }
        });
        let location = found.map_err(|e| (name.clone(), e.to_string()))?;
        self.samples.push(ir::Sample {
            name,
            file: location.file,
            offset: location.offset,
            len: location.size,
            channels: 0,
            frames: 0,
            rate: 0,
            keystream: location.keystream,
            raw: None,
        });
        Ok(self.samples.len() - 1)
    }

    /// The library's containers, opened on first use with the archives the
    /// resolver already has open.
    fn resources(&mut self) -> &mut Resources {
        let (path, preferred, resolver) = (self.path, self.preferred.as_deref(), &*self.resolver);
        self.resources.get_or_insert_with(|| {
            Resources::open_sharing_preferring(path, preferred, &mut |p| resolver.opened(p))
        })
    }

    /// The responses in the library's `ir_samples` folder (including
    /// subfolders), which a script's `load_ir_sample` names, as (lowercase
    /// path/stem without extension, index into [`Self::samples`]). Only
    /// located, not read.
    pub(crate) fn library(&mut self) -> Vec<(String, usize)> {
        let names = self.resources().under("ir_samples");
        let mut out: Vec<(String, usize)> = Vec::new();
        for n in names {
            let Ok(idx) = self.sample(format!("Resources/ir_samples/{n}")) else {
                continue;
            };
            let rel = n
                .rsplit_once('.')
                .map_or(n.as_str(), |(stem, _)| stem)
                .to_lowercase();
            if !out.iter().any(|(k, _)| k == &rel) {
                out.push((rel.clone(), idx));
            }
            if let Some((_, bare)) = rel.rsplit_once('/')
                && !bare.is_empty()
                && !out.iter().any(|(k, _)| k == bare)
            {
                out.push((bare.to_owned(), idx));
            }
        }
        out
    }
}

/// The Convolution's script knobs, measured natively: a write rendered
/// through the response (rig: tools/kontakt-oracle/fxrig.py, set from
/// `on note`, `generic` 1; a write in `on init` is lost to the preset's
/// own load). Predelay moves the wet onset `2·(151^x − 1)` ms (x 0.1, .25,
/// .5, .75, 1 → 1.29, 5.0, 22.6, 84.2, 300 ms, within 0.2 ms); the cuts
/// are `20·1000^x` Hz (low cut 0, .25, .5 → 20.6, 112, 600 Hz; high-pass
/// .5, .75 → 634, 3591 Hz, fitted as the second-order Butterworths the
/// response is shaped with).
///
/// ponytail: the ER/LR boundary (no corpus script writes it, and its saved
/// units are unmeasured) is not carried.
pub(crate) fn script_knobs() -> [(&'static str, ir::KnobTarget, ir::Law); 10] {
    use ir::ImpulseKnob::{AutoGain, Cut, ErLrBoundary, PredelayMs, Reverse, Size};
    use ir::KnobTarget::Impulse;
    let predelay: Vec<f32> = (0..=32)
        .map(|i| kontra_law::kontakt::CONVOLUTION_PREDELAY.eval(i as f32 / 32.0))
        .collect();
    let hz = || ir::Law::Exp {
        lo: 20.0,
        hi: 20_000.0,
    };
    let cut = |late, high| Impulse(Cut { late, high });
    let size = || ir::Law::Linear { lo: 0.5, hi: 1.5 };
    let on = || ir::Law::Breakpoints([(0.0, 0.0, 0.0), (1e-6, 1.0, 0.0), (1.0, 1.0, 0.0)].into());
    [
        (
            "$ENGINE_PAR_IRC_PREDELAY",
            Impulse(PredelayMs),
            ir::Law::Table(predelay.into()),
        ),
        ("$ENGINE_PAR_IRC_FREQ_HIGHPASS_ER", cut(false, false), hz()),
        ("$ENGINE_PAR_IRC_FREQ_LOWPASS_ER", cut(false, true), hz()),
        ("$ENGINE_PAR_IRC_FREQ_HIGHPASS_LR", cut(true, false), hz()),
        ("$ENGINE_PAR_IRC_FREQ_LOWPASS_LR", cut(true, true), hz()),
        // The size knob's 0.5..1.5, linear (its text reads 50..150 %, 2026-11-25).
        (
            "$ENGINE_PAR_IRC_LENGTH_RATIO_ER",
            Impulse(Size { late: false }),
            size(),
        ),
        (
            "$ENGINE_PAR_IRC_LENGTH_RATIO_LR",
            Impulse(Size { late: true }),
            size(),
        ),
        (
            "$ENGINE_PAR_IRC_ER_LR_BOUNDARY",
            Impulse(ErLrBoundary),
            ir::Law::Linear { lo: 0.0, hi: 1.0 },
        ),
        ("$ENGINE_PAR_IRC_AUTO_GAIN", Impulse(AutoGain), on()),
        ("$ENGINE_PAR_IRC_REVERSE", Impulse(Reverse), on()),
    ]
}

/// Reads the two counted `f32` IR volume-envelope curves (`x` time fractions and `db` levels,
/// up to 8 points each) directly from a Convolution (`0x16` v`0x60`/`0x70`) public payload.
///
/// Binary prefix before the curves is 45 bytes: `f32` (S.Rate) + `i32` (block) + `8×f32`
/// (predelay, early/late size/lo/hi, crossover) + `5×u8` (flags). `EffectParameters::read`
/// only surfaces depth-0 fields and omits these nested curves, so reading them directly
/// preserves the saved IR envelope.
fn read_envelope_curves(public: &[u8]) -> Option<(Vec<f32>, Vec<f32>)> {
    const CURVES_OFFSET: usize = 45;
    const MAX_POINTS: usize = 8;
    let mut pos = CURVES_OFFSET;
    let mut read_curve = || -> Option<Vec<f32>> {
        let raw_count = u32::from_le_bytes(public.get(pos..pos + 4)?.try_into().ok()?);
        pos += 4;
        let count = usize::try_from(raw_count).ok()?.min(MAX_POINTS);
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let v = f32::from_le_bytes(public.get(pos..pos + 4)?.try_into().ok()?);
            pos += 4;
            if !v.is_finite() {
                return None;
            }
            out.push(v);
        }
        Some(out)
    };
    let x = read_curve()?;
    let db = read_curve()?;
    (x.len() >= 2 && db.len() >= 2).then_some((x, db))
}

/// Packs arbitrary-length `(x, db)` IR envelope vectors (2..=N points) into 8
/// sorted `[time_frac, db]` knots for [`ir::Impulse::envelope`].
pub(crate) fn pack_envelope_knots(x: &[f32], db: &[f32]) -> [[f32; 2]; 8] {
    let mut pairs: Vec<[f32; 2]> = x
        .iter()
        .zip(db)
        .map(|(&xi, &di)| [xi.clamp(0.0, 1.0), di.clamp(-96.0, 24.0)])
        .collect();
    if pairs.is_empty() {
        return [[0.0, 0.0]; 8];
    }
    pairs.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if let Ok(exact) = <[[f32; 2]; 8]>::try_from(pairs.as_slice()) {
        return exact;
    }
    let last = (pairs.len() - 1) as f32;
    let fallback = pairs.last().copied().unwrap_or([1.0, 0.0]);
    std::array::from_fn(|i| {
        if pairs.len() < 8 {
            pairs.get(i).copied().unwrap_or(fallback)
        } else {
            let pos = i as f32 / 7.0 * last;
            let lo = (pos.floor() as usize).min(pairs.len() - 1);
            let hi = (lo + 1).min(pairs.len() - 1);
            let t = pos - lo as f32;
            let a = pairs.get(lo).copied().unwrap_or(fallback);
            let b = pairs.get(hi).copied().unwrap_or(a);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        }
    })
}

fn resources_relative(path: &str) -> &str {
    path.match_indices('/')
        .rev()
        .find_map(|(end, _)| {
            let component = path[..end].rsplit('/').next()?;
            component
                .eq_ignore_ascii_case("Resources")
                .then(|| &path[end + 1..])
        })
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_impulses_use_their_own_file_ids() {
        let path = Path::new("Base.nki");
        let mut resolver = Resolver::new(path, None).unwrap();
        let files = HashMap::from([(0, "Base.nki".into()), (1, "base.wav".into())]);
        let mut ir = Impulses::new(files, &mut resolver, path, None, None);
        ir.snapshot = true;
        assert_eq!(ir.file(0).as_deref(), Some("base.wav"));
        ir.snapshot_files = Some(HashMap::from([(1, "cabinet.ncw".into())]));
        assert_eq!(ir.file(1).as_deref(), Some("cabinet.ncw"));
        assert_eq!(ir.file(0), None);
        ir.snapshot = false;
        assert_eq!(ir.file(1).as_deref(), Some("base.wav"));
    }

    #[test]
    fn resource_suffix_keeps_components_that_only_end_in_resources() {
        assert_eq!(
            resources_relative("prefix/ReSoUrCeS/IRs/customresources/Hall.wav"),
            "IRs/customresources/Hall.wav"
        );
        assert_eq!(
            resources_relative("customresources/Hall.wav"),
            "customresources/Hall.wav"
        );
    }

    #[test]
    fn pack_envelope_knots_preserves_and_resamples_variable_length_curves() {
        let knots = pack_envelope_knots(&[0.0, 0.2, 1.0], &[-40.0, 0.0, -24.0]);
        assert!((knots[0][0] - 0.0).abs() < 1e-6);
        assert!((knots[0][1] - (-40.0)).abs() < 1e-6);
        assert!((knots[1][0] - 0.2).abs() < 1e-6);
        assert!((knots[1][1] - 0.0).abs() < 1e-6);
        assert!((knots[7][0] - 1.0).abs() < 1e-6);
        assert!((knots[7][1] - (-24.0)).abs() < 1e-6);
    }

    #[test]
    fn read_envelope_curves_parses_real_convolution_payload() {
        let mut pub_bytes = Vec::new();
        pub_bytes.extend(1.0f32.to_le_bytes()); // S.Rate
        pub_bytes.extend(1024i32.to_le_bytes()); // block size
        for v in [0.0f32, 1.0, 20.0, 20_000.0, 1.0, 20.0, 20_000.0, -1.0] {
            pub_bytes.extend(v.to_le_bytes());
        }
        pub_bytes.extend([0u8, 1, 1, 0, 1]); // flags: auto_gain + preserve_len + envelope=1
        assert_eq!(pub_bytes.len(), 45);
        let xs = [0.0f32, 0.25, 0.6, 1.0];
        let dbs = [-24.0f32, 0.0, -6.0, -48.0];
        pub_bytes.extend((xs.len() as u32).to_le_bytes());
        for v in xs {
            pub_bytes.extend(v.to_le_bytes());
        }
        pub_bytes.extend((dbs.len() as u32).to_le_bytes());
        for v in dbs {
            pub_bytes.extend(v.to_le_bytes());
        }
        pub_bytes.extend(0i32.to_le_bytes()); // file index

        // Verify EffectParameters::read accepts the payload and read_envelope_curves extracts it.
        assert!(
            EffectParameters::read(0x16, 0x70, &pub_bytes)
                .unwrap()
                .is_some()
        );
        let (got_x, got_db) = read_envelope_curves(&pub_bytes).expect("envelope curves");
        assert_eq!(got_x, xs);
        assert_eq!(got_db, dbs);
        let packed = pack_envelope_knots(&got_x, &got_db);
        assert!((packed[0][1] - (-24.0)).abs() < 1e-6);
        assert!((packed[1][1] - 0.0).abs() < 1e-6);
        assert!((packed[7][1] - (-48.0)).abs() < 1e-6);
    }
}
