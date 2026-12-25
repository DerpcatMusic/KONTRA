//! SFZ v1/v2/ARIA modulation, LFO, EG, EQ, pitch-bend, keytrack, and curve
//! translation onto [`kontra_ir::Group`].

use std::collections::{BTreeMap, BTreeSet};

use kontra_format::Notes;
use kontra_format::math::parse_midi_note;
use kontra_ir as ir;

use crate::laws;
use crate::parse::Opcodes;

/// Parsed SFZ v2/ARIA CC modulation target family.
const CC_MOD_PREFIXES: &[&str] = &[
    "gain_cc",
    "gain_oncc",
    "gain_curvecc",
    "gain_smoothcc",
    "volume_cc",
    "volume_oncc",
    "volume_curvecc",
    "volume_smoothcc",
    "amplitude_cc",
    "amplitude_oncc",
    "amplitude_curvecc",
    "amplitude_smoothcc",
    "cutoff_cc",
    "cutoff_oncc",
    "cutoff_curvecc",
    "cutoff_smoothcc",
    "resonance_cc",
    "resonance_oncc",
    "resonance_curvecc",
    "resonance_smoothcc",
    "pan_cc",
    "pan_oncc",
    "pan_curvecc",
    "pan_smoothcc",
    "tune_cc",
    "tune_oncc",
    "tune_curvecc",
    "tune_smoothcc",
    "pitch_cc",
    "pitch_oncc",
    "pitch_curvecc",
    "pitch_smoothcc",
    "eq1_gaincc",
    "eq1_gain_oncc",
    "eq1_gain_curvecc",
    "eq1_gain_smoothcc",
    "eq2_gaincc",
    "eq2_gain_oncc",
    "eq2_gain_curvecc",
    "eq2_gain_smoothcc",
    "eq3_gaincc",
    "eq3_gain_oncc",
    "eq3_gain_curvecc",
    "eq3_gain_smoothcc",
    "eq1_freqcc",
    "eq1_freq_oncc",
    "eq1_freq_curvecc",
    "eq1_freq_smoothcc",
    "eq2_freqcc",
    "eq2_freq_oncc",
    "eq2_freq_curvecc",
    "eq2_freq_smoothcc",
    "eq3_freqcc",
    "eq3_freq_oncc",
    "eq3_freq_curvecc",
    "eq3_freq_smoothcc",
    "eq1_bwcc",
    "eq1_bw_oncc",
    "eq1_bw_curvecc",
    "eq1_bw_smoothcc",
    "eq2_bwcc",
    "eq2_bw_oncc",
    "eq2_bw_curvecc",
    "eq2_bw_smoothcc",
    "eq3_bwcc",
    "eq3_bw_oncc",
    "eq3_bw_curvecc",
    "eq3_bw_smoothcc",
    "amplfo_depthcc",
    "amplfo_depth_oncc",
    "amplfo_depth_curvecc",
    "amplfo_depth_smoothcc",
    "amplfo_freqcc",
    "amplfo_freq_oncc",
    "amplfo_freq_curvecc",
    "amplfo_freq_smoothcc",
    "pitchlfo_depthcc",
    "pitchlfo_depth_oncc",
    "pitchlfo_depth_curvecc",
    "pitchlfo_depth_smoothcc",
    "pitchlfo_freqcc",
    "pitchlfo_freq_oncc",
    "pitchlfo_freq_curvecc",
    "pitchlfo_freq_smoothcc",
    "fillfo_depthcc",
    "fillfo_depth_oncc",
    "fillfo_depth_curvecc",
    "fillfo_depth_smoothcc",
    "fillfo_freqcc",
    "fillfo_freq_oncc",
    "fillfo_freq_curvecc",
    "fillfo_freq_smoothcc",
    "pitcheg_depth_oncc",
    "pitcheg_depth_curvecc",
    "pitcheg_depth_smoothcc",
    "fileg_depth_oncc",
    "fileg_depth_curvecc",
    "fileg_depth_smoothcc",
];

/// Returns `true` if `name` is a recognized CC modulation or numbered `lfoNN_*` opcode.
pub(crate) fn is_mod_opcode(name: &str) -> bool {
    if CC_MOD_PREFIXES.iter().any(|p| cc_number(name, p).is_some()) {
        return true;
    }
    if let Some((_, tail)) = parse_numbered_lfo(name) {
        return is_numbered_lfo_tail(tail);
    }
    false
}

/// Parses `lfo01_freq` / `lfo1_pitch_oncc1` into `(lfo_num, tail)` (`lfo_num` in `1..=99`).
pub(crate) fn parse_numbered_lfo(name: &str) -> Option<(u8, &str)> {
    let rest = name.strip_prefix("lfo")?;
    let (digits, tail) = rest.split_once('_')?;
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u8 = digits.parse().ok()?;
    (num >= 1).then_some((num, tail))
}

fn is_numbered_lfo_tail(tail: &str) -> bool {
    if matches!(
        tail,
        "freq"
            | "wave"
            | "phase"
            | "delay"
            | "fade"
            | "count"
            | "beats"
            | "pitch"
            | "volume"
            | "cutoff"
            | "resonance"
            | "pan"
            | "eq1gain"
            | "eq2gain"
            | "eq3gain"
    ) {
        return true;
    }
    const BASES: &[&str] = &[
        "freq",
        "pitch",
        "volume",
        "cutoff",
        "resonance",
        "pan",
        "eq1gain",
        "eq2gain",
        "eq3gain",
    ];
    for base in BASES {
        if let Some(mod_tail) = tail.strip_prefix(base) {
            for pfx in ["_oncc", "_cc", "cc", "_curvecc", "_smoothcc"] {
                if cc_number(mod_tail, pfx).is_some() {
                    return true;
                }
            }
        }
    }
    false
}

pub(crate) fn cc_number(name: &str, prefix: &str) -> Option<u8> {
    name.strip_prefix(prefix)?
        .parse()
        .ok()
        .filter(|cc: &u8| *cc <= 127)
}

/// Whether the region carries any filter modulation requiring a voice filter insert.
pub(crate) fn has_filter_modulation(ops: &Opcodes) -> bool {
    if ops.contains_key("fil_veltrack")
        || ops.contains_key("fil_keytrack")
        || ops.contains_key("fillfo_depth")
        || ops.contains_key("fillfo_depthchanaft")
        || ops.contains_key("fillfo_depthpolyaft")
        || ops.contains_key("fileg_depth")
        || ops.contains_key("fileg_vel2depth")
    {
        return true;
    }
    ops.keys().any(|k| {
        cc_number(k, "cutoff_cc").is_some()
            || cc_number(k, "cutoff_oncc").is_some()
            || cc_number(k, "resonance_cc").is_some()
            || cc_number(k, "resonance_oncc").is_some()
            || cc_number(k, "fillfo_depthcc").is_some()
            || cc_number(k, "fillfo_depth_oncc").is_some()
            || cc_number(k, "fileg_depth_oncc").is_some()
            || parse_numbered_lfo(k).is_some_and(|(_, tail)| {
                tail == "cutoff"
                    || tail == "resonance"
                    || tail.starts_with("cutoff_oncc")
                    || tail.starts_with("cutoff_cc")
                    || tail.starts_with("resonance_oncc")
                    || tail.starts_with("resonance_cc")
            })
    })
}

/// Builds a 3-band voice EQ insert when any `eq1..3_*` band has non-zero gain or modulation.
pub(crate) fn build_eq(ops: &Opcodes, notes: &mut Notes) -> Option<ir::Effect> {
    let mut bells = [ir::Bell::FLAT; 4];
    let mut active = false;

    for band in 0usize..3 {
        let n = band + 1;
        let freq_key = format!("eq{n}_freq");
        let bw_key = format!("eq{n}_bw");
        let gain_key = format!("eq{n}_gain");
        let vel2gain_key = format!("eq{n}_vel2gain");
        let vel2freq_key = format!("eq{n}_vel2freq");
        let cc_mod = ops.keys().any(|k| {
            cc_number(k, &format!("eq{n}_gaincc")).is_some()
                || cc_number(k, &format!("eq{n}_gain_oncc")).is_some()
                || cc_number(k, &format!("eq{n}_freqcc")).is_some()
                || cc_number(k, &format!("eq{n}_freq_oncc")).is_some()
                || cc_number(k, &format!("eq{n}_bwcc")).is_some()
                || cc_number(k, &format!("eq{n}_bw_oncc")).is_some()
                || parse_numbered_lfo(k).is_some_and(|(_, tail)| {
                    tail == format!("eq{n}gain") || tail.starts_with(&format!("eq{n}gain_"))
                })
        });

        let gain_db = parse_num(ops, &gain_key, notes).unwrap_or(0.0);
        let has_vel = ops.contains_key(&vel2gain_key) || ops.contains_key(&vel2freq_key);
        if gain_db != 0.0 || cc_mod || has_vel {
            active = true;
        }
        let hz = parse_num(ops, &freq_key, notes)
            .unwrap_or_else(|| laws::EQ_DEFAULT_HZ.get(band).copied().unwrap_or(500.0))
            .clamp(20.0, 22_000.0) as f32;
        let bw = parse_num(ops, &bw_key, notes).unwrap_or(1.0);
        let q = laws::bw_to_q(bw);
        if let Some(slot) = bells.get_mut(band) {
            *slot = ir::Bell {
                shape: ir::Shape::Peak,
                hz,
                q,
                gain_db: gain_db.clamp(-96.0, 24.0) as f32,
            };
        }
    }

    active.then_some(ir::Effect {
        kind: ir::EffectKind::Eq(bells),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })
}

/// Applies all SFZ v1/v2/ARIA modulations (bend, keytrack, filter veltrack,
/// CC modulations with `<curve>`, v1/v2 LFOs, pitch/filter EGs, EQ modulations)
/// onto `group`.
pub(crate) fn apply_modulations(
    ops: &Opcodes,
    curves: &BTreeMap<u16, Vec<f32>>,
    cc_initials: &BTreeMap<u8, u8>,
    filter_slot: Option<u8>,
    eq_slot: Option<u8>,
    group: &mut ir::Group,
    notes: &mut Notes,
) {
    let mut cx = ModBuild {
        ops,
        curves,
        cc_initials,
        filter_slot,
        eq_slot,
        group,
        notes,
    };
    cx.pitch_bend();
    cx.amp_keytrack();
    cx.filter_tracking();
    cx.eq_velocity_and_cc();
    cx.cc_modulations();
    cx.v1_lfos();
    cx.numbered_lfos();
    cx.pitch_and_filter_egs();
}

struct ModBuild<'a> {
    ops: &'a Opcodes,
    curves: &'a BTreeMap<u16, Vec<f32>>,
    cc_initials: &'a BTreeMap<u8, u8>,
    filter_slot: Option<u8>,
    eq_slot: Option<u8>,
    group: &'a mut ir::Group,
    notes: &'a mut Notes,
}

impl ModBuild<'_> {
    fn num(&mut self, key: &str) -> Option<f64> {
        parse_num(self.ops, key, self.notes)
    }

    fn cc_source(&self, cc: u8) -> ir::Source {
        match self.cc_initials.get(&cc).copied() {
            Some(start) => ir::Source::ControllerFrom { cc, start },
            None => ir::Source::Controller(cc),
        }
    }

    fn curve_table(&mut self, curve_idx: u16) -> Option<Vec<f32>> {
        if let Some(tbl) = self.curves.get(&curve_idx) {
            return Some(tbl.clone());
        }
        if let Some(tbl) = laws::builtin_curve(curve_idx) {
            return Some(tbl);
        }
        self.notes.add(
            ir::Impact::Audible,
            "missing curve_index",
            curve_idx.to_string(),
        );
        None
    }

    /// Resolves a CC source with optional `*_curveccN` shaping into `ir::Source`
    /// and its optional `*_smoothccN` smoothing time (ms).
    fn cc_shaped_source(
        &mut self,
        cc: u8,
        curve_key: Option<&str>,
        smooth_key: Option<&str>,
    ) -> (ir::Source, Option<Vec<f32>>, f32) {
        let base_src = self.cc_source(cc);
        let smooth_ms = smooth_key
            .and_then(|k| self.num(k))
            .map_or(0.0, |v| v.max(0.0) as f32);
        let table = curve_key
            .and_then(|k| self.num(k))
            .map(|v| v.clamp(0.0, 255.0).round() as u16)
            .and_then(|idx| self.curve_table(idx));
        let source = match &table {
            Some(tbl) => {
                let idx = push_shaper(
                    self.group,
                    ir::Transfer {
                        source: base_src,
                        table: tbl.clone(),
                        smooth_s: 0.0,
                        stepped: false,
                    },
                );
                ir::Source::Shaped(idx)
            }
            None => base_src,
        };
        (source, table, smooth_ms)
    }

    /// Emits an exact dB volume modulation for `db(x) = amount_db * curve(x)` over `0..=1`
    /// (shifting `group.volume_db` by `max_db` so `GainCurve::Decibels` matches both
    /// positive boosts and negative cuts across arbitrary `<curve>` shapes).
    fn push_db_volume_mod(
        &mut self,
        name: String,
        base_source: ir::Source,
        curve_table: Option<Vec<f32>>,
        amount_db: f32,
        smooth_ms: f32,
    ) {
        if amount_db == 0.0 || !amount_db.is_finite() {
            return;
        }
        let samples: Vec<f32> = curve_table.unwrap_or_else(|| vec![0.0, 1.0]);
        let mut min_db = f32::INFINITY;
        let mut max_db = f32::NEG_INFINITY;
        for &c in &samples {
            let db = amount_db * c;
            min_db = min_db.min(db);
            max_db = max_db.max(db);
        }
        let span = max_db - min_db;
        if span <= 1e-6 {
            self.group.volume_db += max_db;
            return;
        }
        self.group.volume_db += max_db;
        let norm_table: Vec<f32> = samples
            .iter()
            .map(|&c| ((amount_db * c - min_db) / span).clamp(0.0, 1.0))
            .collect();
        // Fast path: identity linear table `[0.0, 1.0]` needs no extra shaper.
        let source = if let [a, b] = norm_table.as_slice()
            && (*a - 0.0).abs() < 1e-6
            && (*b - 1.0).abs() < 1e-6
        {
            base_source
        } else {
            let idx = push_shaper(
                self.group,
                ir::Transfer {
                    source: base_source,
                    table: norm_table,
                    smooth_s: 0.0,
                    stepped: false,
                },
            );
            ir::Source::Shaped(idx)
        };
        push_mod(
            self.group,
            name,
            ir::ModRoute::new(source, ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Decibels(span)))
                .smooth(smooth_ms),
        );
    }

    /// `bend_up` / `bend_down` (cents, defaults +200 / -200 when either is set).
    fn pitch_bend(&mut self) {
        let up_opt = self.num("bend_up");
        let down_opt = self.num("bend_down");
        if up_opt.is_none() && down_opt.is_none() {
            return;
        }
        let up = up_opt.unwrap_or(200.0).clamp(-9_600.0, 9_600.0) as f32;
        let down = down_opt.unwrap_or(-200.0).clamp(-9_600.0, 9_600.0) as f32;
        if up == 0.0 && down == 0.0 {
            return;
        }
        if (up + down).abs() < 1e-4 {
            push_mod(
                self.group,
                "pitch_bend".into(),
                ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0)
                    .span(up / 100.0),
            );
        } else {
            // PitchBend (-1..=1) enters Transfer as (x + 1)/2: 0=down, 0.5=center, 1=up.
            let max_abs = up.abs().max(down.abs());
            let shaper = push_shaper(
                self.group,
                ir::Transfer {
                    source: ir::Source::PitchBend,
                    table: vec![down / max_abs, 0.0, up / max_abs],
                    smooth_s: 0.0,
                    stepped: false,
                },
            );
            push_mod(
                self.group,
                "pitch_bend".into(),
                ir::ModRoute::new(ir::Source::Shaped(shaper), ir::ParamAddr::Pitch, 1.0)
                    .span(max_abs / 100.0),
            );
        }
    }

    /// `amp_keytrack` (dB per key around `amp_keycenter`, default 60).
    fn amp_keytrack(&mut self) {
        let Some(db_per_key) = self.num("amp_keytrack") else {
            return;
        };
        let db_per_key = db_per_key.clamp(-96.0, 12.0) as f32;
        if db_per_key == 0.0 {
            return;
        }
        let center = self
            .ops
            .get("amp_keycenter")
            .and_then(|s| parse_midi_note(s))
            .unwrap_or(60);
        let lo_db = (0.0 - f32::from(center)) * db_per_key;
        let hi_db = (127.0 - f32::from(center)) * db_per_key;
        let min_db = lo_db.min(hi_db);
        let max_db = lo_db.max(hi_db);
        let span = max_db - min_db;
        if span <= 1e-6 {
            return;
        }
        self.group.volume_db += max_db;
        let shaper = push_shaper(
            self.group,
            ir::Transfer {
                source: ir::Source::Key,
                table: vec![(lo_db - min_db) / span, (hi_db - min_db) / span],
                smooth_s: 0.0,
                stepped: false,
            },
        );
        push_mod(
            self.group,
            "amp_keytrack".into(),
            ir::ModRoute::new(ir::Source::Shaped(shaper), ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Decibels(span))),
        );
    }

    /// `fil_veltrack` (cents) and `fil_keytrack` (cents/key around `fil_keycenter`).
    fn filter_tracking(&mut self) {
        let Some(insert) = self.filter_slot else {
            return;
        };
        if let Some(cents) = self.num("fil_veltrack") {
            let cents = cents.clamp(-9_600.0, 9_600.0);
            if cents != 0.0 {
                push_mod(
                    self.group,
                    "fil_veltrack".into(),
                    ir::ModRoute::new(
                        ir::Source::Velocity,
                        ir::ParamAddr::FilterCutoff { insert },
                        laws::cutoff_cents_depth(cents),
                    ),
                );
            }
        }
        if let Some(cents_per_key) = self.num("fil_keytrack") {
            let cents_per_key = cents_per_key.clamp(-1_200.0, 1_200.0);
            if cents_per_key != 0.0 {
                let center = self
                    .ops
                    .get("fil_keycenter")
                    .and_then(|s| parse_midi_note(s))
                    .unwrap_or(60);
                let lo = (0.0 - f64::from(center)) * cents_per_key;
                let hi = (127.0 - f64::from(center)) * cents_per_key;
                let max_abs = lo.abs().max(hi.abs());
                if max_abs > 1e-6 {
                    let shaper = push_shaper(
                        self.group,
                        ir::Transfer {
                            source: ir::Source::Key,
                            table: vec![(lo / max_abs) as f32, (hi / max_abs) as f32],
                            smooth_s: 0.0,
                            stepped: false,
                        },
                    );
                    push_mod(
                        self.group,
                        "fil_keytrack".into(),
                        ir::ModRoute::new(
                            ir::Source::Shaped(shaper),
                            ir::ParamAddr::FilterCutoff { insert },
                            laws::cutoff_cents_depth(max_abs),
                        ),
                    );
                }
            }
        }
    }

    /// `eq1..3_vel2gain`, `eq1..3_vel2freq`, and `eq1..3_{gain,freq,bw}_{cc,oncc}N`.
    fn eq_velocity_and_cc(&mut self) {
        let Some(insert) = self.eq_slot else {
            return;
        };
        for band in 0u8..3 {
            let n = band + 1;
            if let Some(db) = self.num(&format!("eq{n}_vel2gain"))
                && db != 0.0
            {
                push_mod(
                    self.group,
                    format!("eq{n}_vel2gain"),
                    ir::ModRoute::new(
                        ir::Source::Velocity,
                        ir::ParamAddr::EqBandGain { insert, band },
                        db as f32,
                    )
                    .law(ir::RouteLaw::Clamp(24.0)),
                );
            }
            if let Some(hz) = self.num(&format!("eq{n}_vel2freq"))
                && hz != 0.0
            {
                push_mod(
                    self.group,
                    format!("eq{n}_vel2freq"),
                    ir::ModRoute::new(
                        ir::Source::Velocity,
                        ir::ParamAddr::EffectParam {
                            insert,
                            param: ir::EffectParam::BellHz(band),
                        },
                        hz as f32,
                    ),
                );
            }

            let gain_ccs = collect_ccs(
                self.ops,
                &[&format!("eq{n}_gaincc"), &format!("eq{n}_gain_oncc")],
            );
            for cc in gain_ccs {
                let val = self
                    .num(&format!("eq{n}_gain_oncc{cc}"))
                    .or_else(|| self.num(&format!("eq{n}_gaincc{cc}")));
                if let Some(db) = val
                    && db != 0.0
                {
                    let (src, _, smooth) = self.cc_shaped_source(
                        cc,
                        Some(&format!("eq{n}_gain_curvecc{cc}")),
                        Some(&format!("eq{n}_gain_smoothcc{cc}")),
                    );
                    push_mod(
                        self.group,
                        format!("eq{n}_gain_oncc{cc}"),
                        ir::ModRoute::new(
                            src,
                            ir::ParamAddr::EqBandGain { insert, band },
                            db as f32,
                        )
                        .law(ir::RouteLaw::Clamp(24.0))
                        .smooth(smooth),
                    );
                }
            }

            let freq_ccs = collect_ccs(
                self.ops,
                &[&format!("eq{n}_freqcc"), &format!("eq{n}_freq_oncc")],
            );
            for cc in freq_ccs {
                let val = self
                    .num(&format!("eq{n}_freq_oncc{cc}"))
                    .or_else(|| self.num(&format!("eq{n}_freqcc{cc}")));
                if let Some(hz) = val
                    && hz != 0.0
                {
                    let (src, _, smooth) = self.cc_shaped_source(
                        cc,
                        Some(&format!("eq{n}_freq_curvecc{cc}")),
                        Some(&format!("eq{n}_freq_smoothcc{cc}")),
                    );
                    push_mod(
                        self.group,
                        format!("eq{n}_freq_oncc{cc}"),
                        ir::ModRoute::new(
                            src,
                            ir::ParamAddr::EffectParam {
                                insert,
                                param: ir::EffectParam::BellHz(band),
                            },
                            hz as f32,
                        )
                        .smooth(smooth),
                    );
                }
            }
        }
    }

    /// Continuous CC modulation opcodes: `gain_ccN` / `volume_onccN` / `amplitude_onccN` /
    /// `cutoff_ccN` / `cutoff_onccN` / `resonance_onccN` / `pan_ccN` / `tune_ccN` / `pitch_onccN`.
    fn cc_modulations(&mut self) {
        // Volume / Gain in dB (`gain_ccN`, `gain_onccN`, `volume_ccN`, `volume_onccN`)
        let vol_ccs = collect_ccs(
            self.ops,
            &["gain_cc", "gain_oncc", "volume_cc", "volume_oncc"],
        );
        for cc in vol_ccs {
            let db = self
                .num(&format!("volume_oncc{cc}"))
                .or_else(|| self.num(&format!("volume_cc{cc}")))
                .or_else(|| self.num(&format!("gain_oncc{cc}")))
                .or_else(|| self.num(&format!("gain_cc{cc}")));
            if let Some(db) = db
                && db != 0.0
            {
                let curve_key = format!("volume_curvecc{cc}");
                let gain_curve_key = format!("gain_curvecc{cc}");
                let smooth_key = format!("volume_smoothcc{cc}");
                let gain_smooth_key = format!("gain_smoothcc{cc}");
                let curve_tbl = self
                    .num(&curve_key)
                    .or_else(|| self.num(&gain_curve_key))
                    .map(|v| v.clamp(0.0, 255.0).round() as u16)
                    .and_then(|idx| self.curve_table(idx));
                let smooth = self
                    .num(&smooth_key)
                    .or_else(|| self.num(&gain_smooth_key))
                    .map_or(0.0, |v| v.max(0.0) as f32);
                self.push_db_volume_mod(
                    format!("gain_oncc{cc}"),
                    self.cc_source(cc),
                    curve_tbl,
                    db as f32,
                    smooth,
                );
            }
        }

        // Linear amplitude percentage (`amplitude_ccN`, `amplitude_onccN`)
        let amp_ccs = collect_ccs(self.ops, &["amplitude_cc", "amplitude_oncc"]);
        for cc in amp_ccs {
            let pct = self
                .num(&format!("amplitude_oncc{cc}"))
                .or_else(|| self.num(&format!("amplitude_cc{cc}")));
            if let Some(pct) = pct
                && pct != 0.0
            {
                let (src, _, smooth) = self.cc_shaped_source(
                    cc,
                    Some(&format!("amplitude_curvecc{cc}")),
                    Some(&format!("amplitude_smoothcc{cc}")),
                );
                let scale = (pct / 100.0).clamp(-4.0, 4.0) as f32;
                if (scale.abs() - 1.0).abs() > 1e-4 {
                    self.group.volume_db += laws::amplitude_db(pct.abs());
                }
                push_mod(
                    self.group,
                    format!("amplitude_oncc{cc}"),
                    ir::ModRoute::new(src, ir::ParamAddr::Volume, scale.signum())
                        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 }))
                        .smooth(smooth),
                );
            }
        }

        // Filter cutoff (`cutoff_ccN`, `cutoff_onccN`) in cents
        if let Some(insert) = self.filter_slot {
            let cut_ccs = collect_ccs(self.ops, &["cutoff_cc", "cutoff_oncc"]);
            for cc in cut_ccs {
                let cents = self
                    .num(&format!("cutoff_oncc{cc}"))
                    .or_else(|| self.num(&format!("cutoff_cc{cc}")));
                if let Some(cents) = cents
                    && cents != 0.0
                {
                    let (src, _, smooth) = self.cc_shaped_source(
                        cc,
                        Some(&format!("cutoff_curvecc{cc}")),
                        Some(&format!("cutoff_smoothcc{cc}")),
                    );
                    push_mod(
                        self.group,
                        format!("cutoff_oncc{cc}"),
                        ir::ModRoute::new(
                            src,
                            ir::ParamAddr::FilterCutoff { insert },
                            laws::cutoff_cents_depth(cents),
                        )
                        .smooth(smooth),
                    );
                }
            }

            // Filter resonance (`resonance_ccN`, `resonance_onccN`) in dB
            let res_ccs = collect_ccs(self.ops, &["resonance_cc", "resonance_oncc"]);
            for cc in res_ccs {
                let db = self
                    .num(&format!("resonance_oncc{cc}"))
                    .or_else(|| self.num(&format!("resonance_cc{cc}")));
                if let Some(db) = db
                    && db != 0.0
                {
                    let (src, _, smooth) = self.cc_shaped_source(
                        cc,
                        Some(&format!("resonance_curvecc{cc}")),
                        Some(&format!("resonance_smoothcc{cc}")),
                    );
                    push_mod(
                        self.group,
                        format!("resonance_oncc{cc}"),
                        ir::ModRoute::new(
                            src,
                            ir::ParamAddr::FilterResonance { insert },
                            laws::resonance_db_depth(db),
                        )
                        .smooth(smooth),
                    );
                }
            }
        }

        // Pan (`pan_ccN`, `pan_onccN`) in -100..=100
        let pan_ccs = collect_ccs(self.ops, &["pan_cc", "pan_oncc"]);
        for cc in pan_ccs {
            let amount = self
                .num(&format!("pan_oncc{cc}"))
                .or_else(|| self.num(&format!("pan_cc{cc}")));
            if let Some(amount) = amount
                && amount != 0.0
            {
                let (src, _, smooth) = self.cc_shaped_source(
                    cc,
                    Some(&format!("pan_curvecc{cc}")),
                    Some(&format!("pan_smoothcc{cc}")),
                );
                push_mod(
                    self.group,
                    format!("pan_oncc{cc}"),
                    ir::ModRoute::new(src, ir::ParamAddr::Pan, (amount / 100.0) as f32)
                        .smooth(smooth),
                );
            }
        }

        // Pitch / Tune (`tune_ccN`, `tune_onccN`, `pitch_ccN`, `pitch_onccN`) in cents
        let pitch_ccs = collect_ccs(
            self.ops,
            &["tune_cc", "tune_oncc", "pitch_cc", "pitch_oncc"],
        );
        for cc in pitch_ccs {
            let cents = self
                .num(&format!("pitch_oncc{cc}"))
                .or_else(|| self.num(&format!("pitch_cc{cc}")))
                .or_else(|| self.num(&format!("tune_oncc{cc}")))
                .or_else(|| self.num(&format!("tune_cc{cc}")));
            if let Some(cents) = cents
                && cents != 0.0
            {
                let curve_k = if self.ops.contains_key(&format!("pitch_curvecc{cc}")) {
                    format!("pitch_curvecc{cc}")
                } else {
                    format!("tune_curvecc{cc}")
                };
                let smooth_k = if self.ops.contains_key(&format!("pitch_smoothcc{cc}")) {
                    format!("pitch_smoothcc{cc}")
                } else {
                    format!("tune_smoothcc{cc}")
                };
                let (src, _, smooth) = self.cc_shaped_source(cc, Some(&curve_k), Some(&smooth_k));
                push_mod(
                    self.group,
                    format!("tune_oncc{cc}"),
                    ir::ModRoute::new(src, ir::ParamAddr::Pitch, 1.0)
                        .span((cents / 100.0) as f32)
                        .smooth(smooth),
                );
            }
        }
    }

    /// SFZ v1 LFOs: `amplfo_*`, `pitchlfo_*`, `fillfo_*`.
    fn v1_lfos(&mut self) {
        self.v1_single_lfo("amplfo", V1LfoTarget::Amp);
        self.v1_single_lfo("pitchlfo", V1LfoTarget::Pitch);
        self.v1_single_lfo("fillfo", V1LfoTarget::Filter);
    }

    fn v1_single_lfo(&mut self, pfx: &str, target: V1LfoTarget) {
        let freq = self.num(&format!("{pfx}_freq")).unwrap_or(0.0);
        let depth = self.num(&format!("{pfx}_depth")).unwrap_or(0.0);
        let depth_chanaft = self.num(&format!("{pfx}_depthchanaft")).unwrap_or(0.0);
        let depth_polyaft = self.num(&format!("{pfx}_depthpolyaft")).unwrap_or(0.0);
        let depth_ccs = collect_ccs(
            self.ops,
            &[&format!("{pfx}_depthcc"), &format!("{pfx}_depth_oncc")],
        );
        let has_depth =
            depth != 0.0 || depth_chanaft != 0.0 || depth_polyaft != 0.0 || !depth_ccs.is_empty();
        if !has_depth {
            return;
        }
        let delay_s = self.num(&format!("{pfx}_delay")).map_or(0.0, laws::seconds);
        let fade_s = self.num(&format!("{pfx}_fade")).map_or(0.0, laws::seconds);
        let lfo_idx = push_lfo(
            self.group,
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(freq.clamp(0.0, 200.0) as f32),
                phase: 0.0,
                fade_ms: (delay_s + fade_s) * 1000.0,
                clock: ir::Clock::Voice,
            },
        );
        let lfo_src = ir::Source::Lfo(lfo_idx);

        if depth != 0.0 {
            self.emit_lfo_target(format!("{pfx}_depth"), lfo_src, target, depth as f32, 0.0);
        }
        if depth_chanaft != 0.0 {
            let blend =
                push_lfo_scaled_blend(self.group, lfo_src, ir::Source::ChannelPressure, None);
            self.emit_lfo_target(
                format!("{pfx}_depthchanaft"),
                ir::Source::Blend(blend),
                target,
                depth_chanaft as f32,
                0.0,
            );
        }
        if depth_polyaft != 0.0 {
            let blend = push_lfo_scaled_blend(self.group, lfo_src, ir::Source::PolyPressure, None);
            self.emit_lfo_target(
                format!("{pfx}_depthpolyaft"),
                ir::Source::Blend(blend),
                target,
                depth_polyaft as f32,
                0.0,
            );
        }
        for cc in depth_ccs {
            let d = self
                .num(&format!("{pfx}_depth_oncc{cc}"))
                .or_else(|| self.num(&format!("{pfx}_depthcc{cc}")))
                .unwrap_or(0.0);
            if d == 0.0 {
                continue;
            }
            let curve_tbl = self
                .num(&format!("{pfx}_depth_curvecc{cc}"))
                .map(|v| v.clamp(0.0, 255.0).round() as u16)
                .and_then(|idx| self.curve_table(idx));
            let smooth = self
                .num(&format!("{pfx}_depth_smoothcc{cc}"))
                .map_or(0.0, |v| v.max(0.0) as f32);
            let blend = push_lfo_scaled_blend(self.group, lfo_src, self.cc_source(cc), curve_tbl);
            self.emit_lfo_target(
                format!("{pfx}_depth_oncc{cc}"),
                ir::Source::Blend(blend),
                target,
                d as f32,
                smooth,
            );
        }
    }

    fn emit_lfo_target(
        &mut self,
        name: String,
        source: ir::Source,
        target: V1LfoTarget,
        amount: f32,
        smooth_ms: f32,
    ) {
        match target {
            V1LfoTarget::Amp => {
                // Centered ±amount dB tremolo (matching SF2 modLfoToVolume).
                let peak = amount.abs();
                self.group.volume_db += peak;
                push_mod(
                    self.group,
                    name,
                    ir::ModRoute::new(source, ir::ParamAddr::Volume, amount.signum())
                        .law(ir::RouteLaw::Gain(ir::Curve::Decibels(2.0 * peak)))
                        .smooth(smooth_ms),
                );
            }
            V1LfoTarget::Pitch => {
                push_mod(
                    self.group,
                    name,
                    ir::ModRoute::new(source, ir::ParamAddr::Pitch, 1.0)
                        .span(amount / 100.0)
                        .smooth(smooth_ms),
                );
            }
            V1LfoTarget::Filter => {
                if let Some(insert) = self.filter_slot {
                    push_mod(
                        self.group,
                        name,
                        ir::ModRoute::new(
                            source,
                            ir::ParamAddr::FilterCutoff { insert },
                            laws::cutoff_cents_depth(f64::from(amount)),
                        )
                        .smooth(smooth_ms),
                    );
                }
            }
            V1LfoTarget::Resonance => {
                if let Some(insert) = self.filter_slot {
                    push_mod(
                        self.group,
                        name,
                        ir::ModRoute::new(
                            source,
                            ir::ParamAddr::FilterResonance { insert },
                            laws::resonance_db_depth(f64::from(amount)),
                        )
                        .smooth(smooth_ms),
                    );
                }
            }
            V1LfoTarget::Pan => {
                push_mod(
                    self.group,
                    name,
                    ir::ModRoute::new(source, ir::ParamAddr::Pan, amount / 100.0).smooth(smooth_ms),
                );
            }
            V1LfoTarget::EqGain(band) => {
                if let Some(insert) = self.eq_slot {
                    push_mod(
                        self.group,
                        name,
                        ir::ModRoute::new(
                            source,
                            ir::ParamAddr::EqBandGain { insert, band },
                            amount,
                        )
                        .law(ir::RouteLaw::Clamp(24.0))
                        .smooth(smooth_ms),
                    );
                }
            }
        }
    }

    /// SFZ v2 / ARIA numbered LFOs (`lfo01_*`, `lfo02_*`, ...).
    fn numbered_lfos(&mut self) {
        // Collect unique LFO prefixes in numeric order, preserving the authored prefix (`lfo01` vs `lfo1`).
        let mut by_num: BTreeMap<u8, BTreeSet<String>> = BTreeMap::new();
        for key in self.ops.keys() {
            if let Some((num, _)) = parse_numbered_lfo(key)
                && let Some((pfx, _)) = key.split_once('_')
            {
                by_num.entry(num).or_default().insert(pfx.to_owned());
            }
        }

        for (num, prefixes) in by_num {
            let pfx_list: Vec<String> = prefixes.into_iter().collect();
            let read_num = |this: &mut Self, suffix: &str| -> Option<f64> {
                pfx_list
                    .iter()
                    .find_map(|p| this.num(&format!("{p}_{suffix}")))
            };

            let wave = match read_num(self, "wave") {
                Some(code) => match laws::lfo_wave(code.round() as i32) {
                    Some(w) => w,
                    None => {
                        self.notes.add(
                            ir::Impact::Audible,
                            &format!("lfo{num:02}_wave"),
                            code.to_string(),
                        );
                        ir::Wave::Triangle
                    }
                },
                None => ir::Wave::Triangle,
            };
            let rate = if let Some(beats) = read_num(self, "beats").filter(|&b| b > 0.0) {
                ir::Rate::Beats(beats as f32)
            } else {
                ir::Rate::Hz(read_num(self, "freq").unwrap_or(0.0).clamp(0.0, 200.0) as f32)
            };
            let phase = read_num(self, "phase").unwrap_or(0.0) as f32;
            let delay_s = read_num(self, "delay").map_or(0.0, laws::seconds);
            let fade_s = read_num(self, "fade").map_or(0.0, laws::seconds);
            let clock = match read_num(self, "count").map(|c| c.round() as i32) {
                Some(1) => ir::Clock::VoiceOneShot,
                _ => ir::Clock::Voice,
            };

            let targets: &[(&str, V1LfoTarget)] = &[
                ("volume", V1LfoTarget::Amp),
                ("pitch", V1LfoTarget::Pitch),
                ("cutoff", V1LfoTarget::Filter),
                ("resonance", V1LfoTarget::Resonance),
                ("pan", V1LfoTarget::Pan),
                ("eq1gain", V1LfoTarget::EqGain(0)),
                ("eq2gain", V1LfoTarget::EqGain(1)),
                ("eq3gain", V1LfoTarget::EqGain(2)),
            ];

            let mut direct_routes = Vec::new();
            let mut cc_routes = Vec::new();
            for &(dest_name, target) in targets {
                if let Some(val) = read_num(self, dest_name)
                    && val != 0.0
                {
                    direct_routes.push((dest_name, target, val as f32));
                }
                let mut ccs = BTreeSet::new();
                for p in &pfx_list {
                    for cc in collect_ccs(
                        self.ops,
                        &[
                            &format!("{p}_{dest_name}_oncc"),
                            &format!("{p}_{dest_name}_cc"),
                            &format!("{p}_{dest_name}cc"),
                        ],
                    ) {
                        ccs.insert(cc);
                    }
                }
                for cc in ccs {
                    let val = pfx_list.iter().find_map(|p| {
                        self.num(&format!("{p}_{dest_name}_oncc{cc}"))
                            .or_else(|| self.num(&format!("{p}_{dest_name}_cc{cc}")))
                            .or_else(|| self.num(&format!("{p}_{dest_name}cc{cc}")))
                    });
                    if let Some(d) = val
                        && d != 0.0
                    {
                        let curve_tbl = pfx_list
                            .iter()
                            .find_map(|p| self.num(&format!("{p}_{dest_name}_curvecc{cc}")))
                            .map(|v| v.clamp(0.0, 255.0).round() as u16)
                            .and_then(|idx| self.curve_table(idx));
                        let smooth = pfx_list
                            .iter()
                            .find_map(|p| self.num(&format!("{p}_{dest_name}_smoothcc{cc}")))
                            .map_or(0.0, |v| v.max(0.0) as f32);
                        cc_routes.push((dest_name, target, cc, d as f32, curve_tbl, smooth));
                    }
                }
            }

            if direct_routes.is_empty() && cc_routes.is_empty() {
                continue;
            }
            let lfo_idx = push_lfo(
                self.group,
                ir::Lfo {
                    wave,
                    rate,
                    phase,
                    fade_ms: (delay_s + fade_s) * 1000.0,
                    clock,
                },
            );
            let lfo_src = ir::Source::Lfo(lfo_idx);

            for (dest_name, target, val) in direct_routes {
                self.emit_lfo_target(
                    format!("lfo{num:02}_{dest_name}"),
                    lfo_src,
                    target,
                    val,
                    0.0,
                );
            }
            for (dest_name, target, cc, d, curve_tbl, smooth) in cc_routes {
                let blend =
                    push_lfo_scaled_blend(self.group, lfo_src, self.cc_source(cc), curve_tbl);
                self.emit_lfo_target(
                    format!("lfo{num:02}_{dest_name}_oncc{cc}"),
                    ir::Source::Blend(blend),
                    target,
                    d,
                    smooth,
                );
            }
        }
    }

    /// SFZ v1/v2 `pitcheg_*` and `fileg_*` modulation envelopes.
    fn pitch_and_filter_egs(&mut self) {
        self.mod_eg("pitcheg", false);
        self.mod_eg("fileg", true);
    }

    fn mod_eg(&mut self, pfx: &str, is_filter: bool) {
        let depth = self.num(&format!("{pfx}_depth")).unwrap_or(0.0);
        let vel2depth = self.num(&format!("{pfx}_vel2depth")).unwrap_or(0.0);
        let depth_ccs = collect_ccs(self.ops, &[&format!("{pfx}_depth_oncc")]);
        if depth == 0.0 && vel2depth == 0.0 && depth_ccs.is_empty() {
            return;
        }
        if is_filter && self.filter_slot.is_none() {
            return;
        }

        let start = self.num(&format!("{pfx}_start")).map_or(0.0, laws::sustain);
        let delay = self.num(&format!("{pfx}_delay")).map_or(0.0, laws::seconds);
        let attack = self
            .num(&format!("{pfx}_attack"))
            .map_or(0.0, laws::seconds);
        let hold = self.num(&format!("{pfx}_hold")).map_or(0.0, laws::seconds);
        let decay = self.num(&format!("{pfx}_decay")).map_or(0.0, laws::seconds);
        let sustain = self
            .num(&format!("{pfx}_sustain"))
            .map_or(1.0, laws::sustain);
        let release = self
            .num(&format!("{pfx}_release"))
            .map_or(0.0, laws::seconds);

        let pt = |s: f32, level: f32| ir::Breakpoint {
            ms: s * 1000.0,
            level,
            curve: 0.0,
        };
        let mut points = Vec::with_capacity(5);
        if delay > 0.0 {
            points.push(pt(delay, start));
        }
        points.push(pt(attack, 1.0));
        if hold > 0.0 {
            points.push(pt(hold, 1.0));
        }
        points.push(pt(decay, sustain));
        let sustain_at = points.len() - 1;
        points.push(pt(release, 0.0));

        let env_idx = push_envelope(
            self.group,
            ir::Breakpoints {
                start,
                points,
                sustain: Some(sustain_at),
                loop_from: None,
                stages: false,
            },
        );
        let env_src = ir::Source::Envelope(env_idx);
        let target = if is_filter {
            V1LfoTarget::Filter
        } else {
            V1LfoTarget::Pitch
        };

        if depth != 0.0 {
            self.emit_lfo_target(
                format!("{pfx}_depth"),
                env_src,
                target,
                depth.clamp(-12_000.0, 12_000.0) as f32,
                0.0,
            );
        }
        if vel2depth != 0.0 {
            let blend = push_unipolar_scaled_blend(self.group, env_src, ir::Source::Velocity, None);
            self.emit_lfo_target(
                format!("{pfx}_vel2depth"),
                ir::Source::Blend(blend),
                target,
                vel2depth.clamp(-12_000.0, 12_000.0) as f32,
                0.0,
            );
        }
        for cc in depth_ccs {
            let d = self
                .num(&format!("{pfx}_depth_oncc{cc}"))
                .unwrap_or(0.0)
                .clamp(-12_000.0, 12_000.0);
            if d == 0.0 {
                continue;
            }
            let curve_tbl = self
                .num(&format!("{pfx}_depth_curvecc{cc}"))
                .map(|v| v.clamp(0.0, 255.0).round() as u16)
                .and_then(|idx| self.curve_table(idx));
            let smooth = self
                .num(&format!("{pfx}_depth_smoothcc{cc}"))
                .map_or(0.0, |v| v.max(0.0) as f32);
            let blend =
                push_unipolar_scaled_blend(self.group, env_src, self.cc_source(cc), curve_tbl);
            self.emit_lfo_target(
                format!("{pfx}_depth_oncc{cc}"),
                ir::Source::Blend(blend),
                target,
                d as f32,
                smooth,
            );
        }
    }
}

#[derive(Clone, Copy)]
enum V1LfoTarget {
    Amp,
    Pitch,
    Filter,
    Resonance,
    Pan,
    EqGain(u8),
}

fn collect_ccs(ops: &Opcodes, prefixes: &[&str]) -> BTreeSet<u8> {
    ops.keys()
        .filter_map(|k| prefixes.iter().find_map(|p| cc_number(k, p)))
        .collect()
}

fn parse_num(ops: &Opcodes, key: &str, notes: &mut Notes) -> Option<f64> {
    let text = ops.get(key)?;
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        _ => {
            notes.add(
                ir::Impact::Audible,
                "invalid value",
                format!("{key}={text}"),
            );
            None
        }
    }
}

fn push_mod(group: &mut ir::Group, name: String, route: ir::ModRoute) {
    group.mods.push(ir::Mod {
        name,
        slot: 0,
        target: 0,
        bypass: false,
        route,
    });
}

fn push_lfo(group: &mut ir::Group, lfo: ir::Lfo) -> u8 {
    let idx = u8::try_from(group.lfos.len()).unwrap_or(u8::MAX);
    group.lfos.push(lfo);
    idx
}

fn push_envelope(group: &mut ir::Group, env: ir::Breakpoints) -> u8 {
    let idx = u8::try_from(group.envelopes.len()).unwrap_or(u8::MAX);
    group.envelopes.push(env);
    idx
}

fn push_shaper(group: &mut ir::Group, transfer: ir::Transfer) -> u8 {
    let idx = u8::try_from(group.shapers.len()).unwrap_or(u8::MAX);
    group.shapers.push(transfer);
    idx
}

/// Builds a `Blend` multiplying bipolar `lfo_src` (`-1..=1`) by `scale_src` (optionally
/// shaped by `curve_table`).
fn push_lfo_scaled_blend(
    group: &mut ir::Group,
    lfo_src: ir::Source,
    scale_src: ir::Source,
    curve_table: Option<Vec<f32>>,
) -> u8 {
    let idx = u8::try_from(group.blends.len()).unwrap_or(u8::MAX);
    group.blends.push(ir::Blend {
        base: 0.0,
        terms: vec![ir::Term {
            input: ir::Transfer {
                source: lfo_src,
                table: vec![-1.0, 1.0],
                ..ir::Transfer::default()
            },
            amount: 1.0,
            factors: vec![ir::Factor {
                input: ir::Transfer {
                    source: scale_src,
                    table: curve_table.unwrap_or_default(),
                    ..ir::Transfer::default()
                },
                depth: 1.0,
            }],
        }],
    });
    idx
}

/// Builds a `Blend` multiplying unipolar `src` (`0..=1`, e.g. envelope) by `scale_src`.
fn push_unipolar_scaled_blend(
    group: &mut ir::Group,
    src: ir::Source,
    scale_src: ir::Source,
    curve_table: Option<Vec<f32>>,
) -> u8 {
    let idx = u8::try_from(group.blends.len()).unwrap_or(u8::MAX);
    group.blends.push(ir::Blend {
        base: 0.0,
        terms: vec![ir::Term {
            input: ir::Transfer {
                source: src,
                ..ir::Transfer::default()
            },
            amount: 1.0,
            factors: vec![ir::Factor {
                input: ir::Transfer {
                    source: scale_src,
                    table: curve_table.unwrap_or_default(),
                    ..ir::Transfer::default()
                },
                depth: 1.0,
            }],
        }],
    });
    idx
}
