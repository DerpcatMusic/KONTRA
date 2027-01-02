//! Declarative single-encoding effect module descriptor.

use kontra_ir as ir;

/// How a module mixes wet and dry audio at the slot boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixMode {
    /// Processes the slot signal in place (`output = 1`, `dry = 0`).
    InPlace,
    /// Runs wet over dry (`output` and `dry` controlled by the slot).
    WetDry,
    /// Blends dry/wet inside the processor itself (`dry = 0`).
    OwnMix,
}

/// Declarative descriptor for one modelled Kontakt effect.
pub struct Module {
    pub id: ir::ModelId,
    pub module_id: u32,
    pub versions: (u32, u32),
    pub name: &'static str,
    pub script_type: i32,
    pub mix: MixMode,
    pub knobs: &'static [ir::SlotKnob],
    pub build: fn(&[f32]) -> Option<ir::EffectKind>,
}

impl Module {
    #[inline]
    pub fn register(&'static self) {
        ir::register_model(self.id, self);
    }

    #[inline]
    #[must_use]
    pub fn build_kind(&self, params: &[f32]) -> Option<ir::EffectKind> {
        (self.build)(params)
    }

    #[must_use]
    pub fn knob_model(&'static self, saved: &[f32]) -> ir::KnobModel {
        self.register();
        ir::KnobModel {
            id: self.id,
            knobs: self.knobs.into(),
            saved: saved.into(),
        }
    }

    #[must_use]
    pub fn slot_type_model(&'static self, model: ir::KnobModel) -> ir::SlotType {
        let dry = match self.mix {
            MixMode::WetDry => 1.0,
            MixMode::InPlace | MixMode::OwnMix => 0.0,
        };
        let effect = (self.build)(&model.saved).map(|kind| ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry,
        });
        ir::SlotType {
            id: self.script_type,
            subtype: false,
            reads: 0,
            kind: self.script_type,
            effect,
            laws: [].into(),
            model: Some(model),
        }
    }

    #[must_use]
    pub fn slot_type(&'static self, saved: &[f32]) -> ir::SlotType {
        self.slot_type_model(self.knob_model(saved))
    }
}

impl ir::EffectModel for Module {
    #[inline]
    fn build(&self, params: &[f32]) -> Option<ir::EffectKind> {
        (self.build)(params)
    }

    fn build_effect(&self, params: &[f32], current: &ir::Effect) -> Option<ir::Effect> {
        let mut kind = (self.build)(params)?;
        if let (ir::EffectKind::SpectralMorph(next), ir::EffectKind::SpectralMorph(prev)) =
            (&mut kind, &current.kind)
            && next.fingerprints.is_none()
        {
            next.fingerprints = prev.fingerprints.clone();
        }
        let dry = if self.id == ids::SUPERGT {
            crate::supergt::dry(*params.get(9)?, current.output)
        } else {
            current.dry
        };
        Some(ir::Effect {
            kind,
            dry,
            ..*current
        })
    }
}

/// Model IDs for all Kontakt effect modules (`ModelId::KONTAKT_BASE + 0..64`).
pub mod ids {
    use kontra_ir::ModelId;

    const B: u16 = ModelId::KONTAKT_BASE;

    macro_rules! model_ids {
        ($($offset:literal => $name:ident),* $(,)?) => {
            $( pub const $name: ModelId = ModelId(B + $offset); )*
        };
    }

    model_ids! {
         0 => TAPE,             1 => SKREAMER,         2 => DSTORTION,        3 => SUPERGT,
         4 => FEEDBACK_COMP,    5 => PHASIS,           6 => FLAIR,            7 => CHORAL,
         8 => BITE,             9 => FREAK,           10 => PSYCHE,          11 => VIBRATO,
        12 => SOLID_EQ,        13 => SOLID_BUS_COMP,  14 => RAUM,            15 => WOWFLUTTER,
        16 => LEGACY_CHORUS,   17 => LEGACY_FLANGER,  18 => REPLIKA,         19 => RINGMOD,
        20 => STEREO_TUNE,     21 => CRY_WAH,         22 => TWIN_DELAY,      23 => PLATE_REVERB,
        24 => ROTATOR,         25 => GATER,           26 => BEAT_MASHER,     27 => BEAT_SLICER,
        28 => REVERSE_GRAIN,   29 => TRANSPOSE_STRETCH, 30 => TWANG,         31 => CABINET,
        32 => JUMP,            33 => VAN51,           34 => AC_BOX,          35 => HOT_SOLO,
        36 => CAT,             37 => BASS_PRO,        38 => SKREAMER_DELUXE, 39 => KOLOR,
        40 => DYX,             41 => CORE_CELL,       42 => BASS_INVADER,    43 => DIRT,
        44 => SUPERFAST_100,   45 => CHAINSAW,        46 => EP_PREAMPS,      47 => FUZZ,
        48 => BIG_FUZZ,        49 => REVERB_DELIGHT,  50 => SURROUND_PANNER,
        51 => LEGACY_DELAY,    64 => LEGACY_PHASER,
    }
}

/// All modules defined in `kontra-kontakt-effects`.
pub static ALL: &[&Module] = &[
    &crate::tape::MODULE,
    &crate::skreamer::MODULE,
    &crate::dstortion::MODULE,
    &crate::supergt::MODULE,
    &crate::dynamics::FEEDBACK_MODULE,
    &crate::phasis::MODULE,
    &crate::flair::MODULE,
    &crate::choral::MODULE,
    &crate::bite::MODULE,
    &crate::freak::MODULE,
    &crate::psyche::MODULE,
    &crate::vibrato::MODULE,
    &crate::delays::DELAY,
    &crate::delays::CHORUS,
    &crate::delays::FLANGER,
    &crate::delays::PHASER,
    &crate::rotator::MODULE,
    &crate::mangling::beat_masher::MODULE,
    &crate::mangling::gater::MODULE,
    &crate::mangling::beat_slicer::MODULE,
    &crate::mangling::reverse_grain::MODULE,
    &crate::mangling::transpose_stretch::MODULE,
    &crate::ringmod::MODULE,
    &crate::stereo_tune::MODULE,
    &crate::cry_wah::MODULE,
    &crate::twin_delay::MODULE,
    &crate::plate_reverb::MODULE,
    &crate::amps::twang::MODULE,
    &crate::cabinet::MODULE,
    &crate::amps::jump::MODULE,
    &crate::amps::van51::MODULE,
    &crate::amps::ac_box::MODULE,
    &crate::amps::hot_solo::MODULE,
    &crate::cat::MODULE,
    &crate::amps::bass_pro::MODULE,
    &crate::skreamer_deluxe::MODULE,
    &crate::kolor::MODULE,
    &crate::dyx::MODULE,
    &crate::core_cell::MODULE,
    &crate::amps::superfast_100::MODULE,
    &crate::fuzz::chainsaw::MODULE,
    &crate::ep_preamps::MODULE,
    &crate::fuzz::fuzz::MODULE,
    &crate::fuzz::big_fuzz::MODULE,
    &crate::reverb_delight::MODULE,
];

macro_rules! knob_table {
    ($($i:literal),* $(,)?) => { [$(ir::SlotKnob::Knob($i)),*] };
}

/// Standard `Knob(0..N)` slice helper for static [`Module`] tables.
pub const KNOBS: [ir::SlotKnob; ir::KnobModel::MAX] = knob_table!(
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23
);

/// Additional modules that require version-aware dispatch (`lookup_ver`) or
/// await loader table registration in `kontra-format-kontakt`.
pub static VERSIONED: &[&Module] = &[
    &crate::amps::bass_invader::MODULE,
    &crate::kolor::dirt::MODULE,
    &crate::surround_panner::MODULE,
];

/// Resolves a module by `(module_id, version)`, disambiguating shared chunk
/// IDs such as `0x54` (Hot Solo v`0x10` vs Bass Invader v`0x51..=0x52`).
#[must_use]
pub fn lookup_ver(module_id: u32, version: u32) -> Option<&'static Module> {
    ALL.iter()
        .chain(VERSIONED)
        .copied()
        .find(|m| m.module_id == module_id && (m.versions.0..=m.versions.1).contains(&version))
}

/// Registers every module in `kontra-kontakt-effects`.
pub fn register_all() {
    for module in ALL.iter().chain(VERSIONED) {
        module.register();
    }
}

/// `$NI_SYNC_UNIT_*` note values in quarter-note beats (0 = free, < 0 = unused).
const SYNC_UNIT_BEATS: [f32; 22] = [
    0.0,
    -1.0,
    -1.0,
    -1.0,
    -1.0,
    4.0,
    8.0 / 3.0,
    2.0,
    4.0 / 3.0,
    1.0,
    2.0 / 3.0,
    -1.0,
    0.5,
    1.0 / 3.0,
    -1.0,
    0.25,
    1.0 / 6.0,
    0.125,
    1.0 / 12.0,
    0.0625,
    1.0 / 24.0,
    1.0 / 64.0,
];

#[must_use]
pub fn sync_beats(unit: i32) -> Option<f32> {
    let b = *SYNC_UNIT_BEATS.get(usize::try_from(unit).ok()?)?;
    (b > 0.0).then_some(b)
}

#[must_use]
pub fn sync_unit(beats: f32) -> i32 {
    if beats <= 1e-9 {
        return 0;
    }
    SYNC_UNIT_BEATS
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, b)| b > 0.0)
        .min_by(|&(_, a), &(_, b)| (a - beats).abs().total_cmp(&(b - beats).abs()))
        .map_or(0, |(i, _)| i as i32)
}

/// Encodes a saved `(synced, beats)` pair into a KSP `$NI_SYNC_UNIT_*` code
/// (`0.0` = `$NI_SYNC_UNIT_ABS` when free-running, else the nearest unit index).
#[must_use]
#[inline]
pub fn sync_code(synced: bool, beats: f32) -> f32 {
    if synced { sync_unit(beats) as f32 } else { 0.0 }
}

#[must_use]
pub fn f32_le(bytes: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).filter(|v| v.is_finite())
}

#[must_use]
pub fn i32_le(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[must_use]
#[inline]
pub fn flag_at(bytes: &[u8], at: usize) -> Option<bool> {
    bytes.get(at).map(|&b| b != 0)
}

#[must_use]
#[inline]
pub const fn bool_f(b: bool) -> f32 {
    if b { 1.0 } else { 0.0 }
}

#[must_use]
#[inline]
pub fn unit(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[must_use]
#[inline]
pub fn eq_db(x: f32, span: f32) -> f32 {
    (unit(x) * 2.0 - 1.0) * span
}

#[must_use]
#[inline]
pub fn exp_range(x: f32, lo: f32, hi: f32) -> f32 {
    lo * (hi / lo).powf(unit(x))
}

/// Sequential little-endian byte reader for saved Kontakt effect records.
pub struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    #[must_use]
    #[inline]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    #[inline]
    pub fn f32(&mut self) -> Option<f32> {
        let v = f32_le(self.bytes, self.pos)?;
        self.pos += 4;
        Some(v)
    }

    #[inline]
    pub fn i32(&mut self) -> Option<i32> {
        let v = i32_le(self.bytes, self.pos)?;
        self.pos += 4;
        Some(v)
    }

    #[inline]
    pub fn bool(&mut self) -> Option<bool> {
        let v = flag_at(self.bytes, self.pos)?;
        self.pos += 1;
        Some(v)
    }

    #[inline]
    pub fn f32_array<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0f32; N];
        for slot in &mut out {
            *slot = self.f32()?;
        }
        Some(out)
    }
}

/// Field type supported by [`crate::define_effect!`] for knob round-tripping
/// and sequential saved-record decoding.
pub trait KnobField: Copy {
    const DEFAULT_LAW: ir::Law;
    fn to_knob(self) -> f32;
    fn from_knob(v: f32) -> Self;
    fn read_saved(cur: &mut Cursor<'_>) -> Option<Self>;
}

impl KnobField for f32 {
    const DEFAULT_LAW: ir::Law = UNIT_LAW;
    #[inline]
    fn to_knob(self) -> f32 {
        self
    }
    #[inline]
    fn from_knob(v: f32) -> Self {
        v
    }
    #[inline]
    fn read_saved(cur: &mut Cursor<'_>) -> Option<Self> {
        cur.f32()
    }
}

impl KnobField for bool {
    const DEFAULT_LAW: ir::Law = RAW_LAW;
    #[inline]
    fn to_knob(self) -> f32 {
        bool_f(self)
    }
    #[inline]
    fn from_knob(v: f32) -> Self {
        v >= 0.5
    }
    #[inline]
    fn read_saved(cur: &mut Cursor<'_>) -> Option<Self> {
        cur.bool()
    }
}

impl KnobField for i32 {
    const DEFAULT_LAW: ir::Law = RAW_LAW;
    #[inline]
    fn to_knob(self) -> f32 {
        self as f32
    }
    #[inline]
    fn from_knob(v: f32) -> Self {
        v.round() as i32
    }
    #[inline]
    fn read_saved(cur: &mut Cursor<'_>) -> Option<Self> {
        cur.i32()
    }
}

pub const UNIT_LAW: ir::Law = ir::Law::Linear { lo: 0.0, hi: 1.0 };
pub const RAW_LAW: ir::Law = ir::Law::Linear { lo: 0.0, hi: 1e6 };

#[must_use]
pub const fn knob_row(
    name: &'static str,
    slot: u8,
    law: ir::Law,
) -> (&'static str, ir::KnobTarget, ir::Law) {
    (name, ir::KnobTarget::Slot(ir::SlotKnob::Knob(slot)), law)
}

/// Builds a compile-time indexed array of `knob_row` entries sharing an `$ENGINE_PAR_` prefix.
#[macro_export]
macro_rules! knob_rows {
    (@law unit) => { $crate::module::UNIT_LAW };
    (@law raw) => { $crate::module::RAW_LAW };
    (@law ($e:expr)) => { $e };
    (@law $e:expr) => { $e };
    ($prefix:literal; $($slot:literal => $suffix:ident : $law:tt),* $(,)?) => {
        [$(
            $crate::module::knob_row(
                concat!("$ENGINE_PAR_", $prefix, stringify!($suffix)),
                $slot,
                $crate::knob_rows!(@law $law),
            )
        ),*]
    };
}

/// Declares `MODULE`, `model_from`, `model`, `slot_type`, and `rows` for an
/// array-backed Kontakt effect (`[f32; N]`) with an existing `INIT` and `build` fn.
#[macro_export]
macro_rules! define_array_effect {
    (
        n: $n:literal,
        id: $id:expr,
        module_id: $module_id:expr,
        versions: $versions:expr,
        name: $name:literal,
        script_type: $script_type:expr,
        mix: $mix:expr,
        build: $build_fn:path,
        prefix: $prefix:literal,
        rows: [ $($slot:literal => $suffix:ident : $law:tt),* $(,)? ]
    ) => {
        pub static MODULE: $crate::module::Module = $crate::module::Module {
            id: $id,
            module_id: $module_id,
            versions: $versions,
            name: $name,
            script_type: $script_type,
            mix: $mix,
            knobs: $crate::module::KNOBS.split_at($n).0,
            build: |p| Some($build_fn(p.try_into().ok()?)),
        };

        pub fn model_from(saved: [f32; $n]) -> kontra_ir::KnobModel {
            MODULE.knob_model(&saved)
        }

        pub fn model() -> kontra_ir::KnobModel {
            model_from(INIT)
        }

        pub fn slot_type() -> kontra_ir::SlotType {
            MODULE.slot_type(&INIT)
        }

        pub fn rows() -> [(&'static str, kontra_ir::KnobTarget, kontra_ir::Law); { 0 $( + { let _ = $slot; 1 } )* }] {
            $crate::knob_rows!($prefix; $($slot => $suffix : $law),*)
        }
    };
}

/// Declares a single-encoding Kontakt effect module (`struct`, `INIT`/`FRESH`,
/// `MODULE`, `model`, `slot_type`, `rows`, and optional sequential `saved`)
/// from one field table.
#[macro_export]
macro_rules! define_effect {
    (@count_rows ) => { 0usize };
    (@count_rows ($f:ident : $ty:ty = $init:expr, $par:literal $(, $law:expr)?) $($rest:tt)*) => {
        1usize + $crate::define_effect!(@count_rows $($rest)*)
    };
    (@count_rows ($f:ident : $ty:ty = $init:expr) $($rest:tt)*) => {
        $crate::define_effect!(@count_rows $($rest)*)
    };

    (@rows $idx:expr; [$($acc:expr,)*]; ) => { [$($acc),*] };
    (@rows $idx:expr; [$($acc:expr,)*]; ($f:ident : $ty:ty = $init:expr, $par:literal, $law:expr) $($rest:tt)*) => {
        $crate::define_effect!(@rows ($idx + 1u8); [$($acc,)* $crate::module::knob_row($par, $idx, $law),]; $($rest)*)
    };
    (@rows $idx:expr; [$($acc:expr,)*]; ($f:ident : $ty:ty = $init:expr, $par:literal) $($rest:tt)*) => {
        $crate::define_effect!(@rows ($idx + 1u8); [$($acc,)* $crate::module::knob_row($par, $idx, <$ty as $crate::module::KnobField>::DEFAULT_LAW),]; $($rest)*)
    };
    (@rows $idx:expr; [$($acc:expr,)*]; ($f:ident : $ty:ty = $init:expr) $($rest:tt)*) => {
        $crate::define_effect!(@rows ($idx + 1u8); [$($acc,)*]; $($rest)*)
    };

    (@saved $Struct:ident; ; $($field:ident : $ty:ty),*) => {};
    (@saved $Struct:ident; $saved_ver:expr; $($field:ident : $ty:ty),*) => {
        #[must_use]
        pub fn saved(version: u16, public: &[u8]) -> Option<$Struct> {
            if version != $saved_ver {
                return None;
            }
            let mut cur = $crate::module::Cursor::new(public);
            Some($Struct {
                $( $field: <$ty as $crate::module::KnobField>::read_saved(&mut cur)?, )*
            })
        }
    };

    (
        struct $Struct:ident,
        init: $InitName:ident,
        id: $id:expr,
        module_id: $module_id:expr,
        versions: $versions:expr,
        name: $name:literal,
        script_type: $script_type:expr,
        mix: $mix:expr,
        $(saved: $saved_ver:expr,)?
        build: $build_fn:expr,
        fields: [
            $( ( $field:ident : $ty:ty = $init:expr $(, $par:literal $(, $law:expr)?)? ) ),* $(,)?
        ]
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $Struct {
            $( pub $field: $ty, )*
        }

        pub const $InitName: $Struct = $Struct {
            $( $field: $init, )*
        };

        $crate::define_effect!(@saved $Struct; $($saved_ver)?; $($field : $ty),*);

        pub static MODULE: $crate::module::Module = $crate::module::Module {
            id: $id,
            module_id: $module_id,
            versions: $versions,
            name: $name,
            script_type: $script_type,
            mix: $mix,
            knobs: $crate::module::KNOBS
                .split_at($crate::define_effect!(@count_rows $( ($field : $ty = $init $(, $par $(, $law)?)?) )*))
                .0,
            build: |v| {
                let [$($field),*] = *v else {
                    return None;
                };
                let s = $Struct {
                    $( $field: <$ty as $crate::module::KnobField>::from_knob($field), )*
                };
                let f: fn($Struct) -> kontra_ir::EffectKind = $build_fn;
                Some(f(s))
            },
        };

        #[must_use]
        pub fn model(s: $Struct) -> kontra_ir::KnobModel {
            MODULE.knob_model(&[
                $( <$ty as $crate::module::KnobField>::to_knob(s.$field), )*
            ])
        }

        #[must_use]
        pub fn slot_type() -> kontra_ir::SlotType {
            MODULE.slot_type_model(model($InitName))
        }

        #[must_use]
        pub fn rows() -> [(&'static str, kontra_ir::KnobTarget, kontra_ir::Law);
            $crate::define_effect!(@count_rows $( ($field : $ty = $init $(, $par $(, $law)?)?) )*)
        ] {
            $crate::define_effect!(
                @rows 0u8; [];
                $( ($field : $ty = $init $(, $par $(, $law)?)?) )*
            )
        }
    };
}

#[cfg(test)]
mod tests {
    use kontra_ir::EffectModel;

    /// A script moving Supercharger GT's MIX from 1 to 0 brings the dry
    /// input back, as the load-time law would have.
    #[test]
    fn supergt_live_mix_moves_the_slot_dry_level() {
        let current = kontra_ir::Effect {
            kind: kontra_ir::EffectKind::Other,
            bypass: false,
            output: 0.8,
            dry: 0.0,
        };
        let mut p = [0.5f32; 10];
        p[3] = 0.0;
        p[4] = 0.0;
        p[8] = 0.0;
        p[9] = 0.0;
        let e = crate::supergt::MODULE.build_effect(&p, &current).unwrap();
        assert!((e.dry - 0.8).abs() < 1e-6, "dry {}", e.dry);
        p[9] = 1.0;
        let e = crate::supergt::MODULE.build_effect(&p, &current).unwrap();
        assert!(e.dry.abs() < 1e-6);
        // Other modules keep the slot's dry level.
        let tape = crate::tape::MODULE.build_effect(&[0.5; 4], &current);
        assert!(tape.is_none_or(|e| e.dry == 0.0));
    }

    #[test]
    fn lookup_ver_disambiguates_hot_solo_vs_bass_invader_and_resolves_dirt() {
        super::register_all();
        let hs = super::lookup_ver(0x54, 0x10).expect("Hot Solo 0x54 v0x10");
        assert_eq!(hs.id, super::ids::HOT_SOLO);
        assert_eq!(hs.script_type, 34);

        for ver in [0x51u32, 0x52] {
            let bi = super::lookup_ver(0x54, ver).expect("Bass Invader 0x54 v0x51/52");
            assert_eq!(bi.id, super::ids::BASS_INVADER);
            assert_eq!(bi.script_type, 48);
        }
        assert!(super::lookup_ver(0x54, 0x50).is_none());

        let dirt = super::lookup_ver(0x67, 0x10).expect("Dirt 0x67 v0x10");
        assert_eq!(dirt.id, super::ids::DIRT);
        assert_eq!(dirt.script_type, 53);

        // Saved-state version gating & roundtrip.
        let mut bi_bytes = Vec::new();
        for f in [0.6f32, 0.4, 0.5, 0.55, 0.7, 0.8, 0.5] {
            bi_bytes.extend(f.to_le_bytes());
        }
        bi_bytes.extend([1u8, 0, 1, 1]);
        assert!(crate::amps::bass_invader::saved(0x10, &bi_bytes).is_none());
        let bi_v51 = crate::amps::bass_invader::saved(0x51, &bi_bytes).unwrap();
        let bi_v52 = crate::amps::bass_invader::saved(0x52, &bi_bytes).unwrap();
        assert!(!bi_v51.mono && bi_v52.mono);
        let bi_model = crate::amps::bass_invader::model(bi_v52);
        assert_eq!(
            bi_model.build(&bi_model.saved),
            Some(kontra_ir::EffectKind::AmpStack(
                crate::amps::bass_invader::amp(bi_v52)
            ))
        );

        let mut dirt_bytes = Vec::new();
        for i in 0..10 {
            dirt_bytes.extend((0.1f32 * (i as f32 + 1.0)).to_le_bytes());
        }
        dirt_bytes.extend([1u8, 0]);
        for i in [1i32, 2, 1] {
            dirt_bytes.extend(i.to_le_bytes());
        }
        let d = crate::kolor::dirt::saved(0x10, &dirt_bytes).unwrap();
        assert!(d.safety_a && !d.safety_b && d.mode_a == 1 && d.mode_b == 2 && d.routing == 1);
        let d_model = crate::kolor::dirt::model(d);
        assert_eq!(
            d_model.build(&d_model.saved),
            Some(kontra_ir::EffectKind::ColorSat(
                crate::kolor::dirt::color_sat(d)
            ))
        );

        // +26 $ENGINE_PAR_* rows (11 Bass Invader + 15 Dirt).
        assert_eq!(crate::amps::bass_invader::rows().len(), 11);
        assert_eq!(crate::kolor::dirt::rows().len(), 15);
    }

    #[test]
    fn dyx_build_effect_preserves_loaded_fingerprints() {
        use kontra_ir::EffectModel;
        use std::sync::Arc;

        let fp: Arc<[[f32; 16]]> = Arc::from(vec![[1.5f32; 16], [-2.0f32; 16]]);
        let saved = crate::dyx::Dyx {
            morph: 0.25,
            amount: 0.6,
            bank: 1,
            tracking: true,
        };
        let mut sm = crate::dyx::spectral_morph(saved);
        sm.fingerprints = Some(Arc::clone(&fp));
        let current = kontra_ir::Effect {
            kind: kontra_ir::EffectKind::SpectralMorph(sm),
            bypass: false,
            output: 0.85,
            dry: 0.0,
        };
        let mut params = crate::dyx::model(saved).saved.into_vec();
        params[0] = 0.9; // live KSP $ENGINE_PAR_EXP_FILTER_MORPH edit
        params[1] = 0.4; // live KSP $ENGINE_PAR_EXP_FILTER_AMOUNT edit

        let rebuilt = crate::dyx::MODULE
            .build_effect(&params, &current)
            .expect("DYX rebuild must succeed");
        match rebuilt.kind {
            kontra_ir::EffectKind::SpectralMorph(next) => {
                assert!((next.morph - 0.9).abs() < 1e-6);
                assert!((next.amount - 0.4).abs() < 1e-6);
                assert_eq!(next.bank, 1);
                assert!(next.tracking);
                let kept = next
                    .fingerprints
                    .expect("fingerprints must be preserved across build_effect");
                assert!(Arc::ptr_eq(&kept, &fp));
            }
            other => panic!("expected SpectralMorph, got {other:?}"),
        }
    }
}
