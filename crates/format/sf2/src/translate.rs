//! One preset into the instrument model (SoundFont 2.01 §8–9): every preset
//! zone's instrument zones become voices, the preset zone's generators added
//! onto the instrument zone's (§9.4). Voices that share their settings share
//! a group; each is one zone. What the IR cannot carry is a diagnostic.

use std::collections::HashMap;
use std::path::Path;

use kontra_format::Notes;
use kontra_ir as ir;

use crate::Error;
use crate::gens::{self, Gens};
use crate::laws;
use crate::modulators;
use crate::parser::{self, LEFT, Modulator, OGG, RIGHT, ROM, SoundFont, ZoneRecords, malformed};

/// Octaves a cutoff route's depth of 1 moves the filter: the generators' ±12000 cents.
const CUTOFF_OCTAVES: f32 = 10.0;
/// One 16-bit bag table's worth of instrument zones, across all references.
const MAX_EXPANDED_ZONES: usize = u16::MAX as usize;
/// Count repeated generator/modulator visits as well as bag visits.
const MAX_EXPANDED_RECORDS: usize = 1 << 20;
/// SoundFont 2.01 §7.10 gives 400 Hz as the lower practical sample rate.
const MIN_PRACTICAL_RATE: u32 = 400;

/// SF2 default modulator spans (§8.4.1–8.4.10).
const VELOCITY_CUTOFF_CENTS: f32 = -2_400.0;
const WHEEL_VIBRATO_CENTS: f32 = 50.0;
const BEND_SEMITONES: f32 = 2.0;
const OUTPUT_CONTROLLERS: ir::OutputControllers = ir::OutputControllers {
    volume: 7,
    pan: 10,
    top_db: 0.0,
    power: 2,
    expression: Some(11),
};

/// An exclusive class (§8.1.2 gen 57): a new note of the class ends the notes sounding in it.
const EXCLUSIVE: ir::VoiceGroup = ir::VoiceGroup {
    voices: 1,
    per_note: true,
    prefer_released: false,
    ..ir::VoiceGroup::DEFAULT
};

/// Parameters describing one zone-walk level (preset or instrument).
struct ZoneWalk<'a> {
    level: &'static str,
    record_unit: &'static str,
    terminal: u16,
    missing_feature: &'static str,
    owner_name: &'a str,
    warn_inst_only: bool,
}

/// The preset whose header is `index` (not the terminal one) of `sf`.
pub(crate) fn preset(
    sf: &SoundFont,
    index: usize,
    path: &Path,
    bytes: Option<&[u8]>,
) -> Result<ir::Instrument, Error> {
    let (Some(head), Some(next)) = (sf.presets.get(index), sf.presets.get(index + 1)) else {
        return Err(malformed("phdr", format!("no preset {index}")));
    };
    let mut build = Build::new(sf, path, bytes);
    if sf.sm24.is_some() {
        build.notes.add(
            ir::Impact::Cosmetic,
            "sm24 24-bit low bytes",
            "played from the 16-bit words",
        );
    }
    let zones = parser::zones((head.bag, next.bag), &sf.pbag, &sf.pgen, &sf.pmod, "pbag")?;
    build.walk_zones(
        &zones,
        ZoneWalk {
            level: "preset",
            record_unit: "preset generator and modulator records",
            terminal: gens::INSTRUMENT,
            missing_feature: "preset zone without an instrument",
            owner_name: &head.name,
            warn_inst_only: true,
        },
        |b, inst, merged, pmods| b.instrument(inst, merged, pmods),
    )?;
    Ok(build.finish(head.name.clone()))
}

struct Build<'a> {
    sf: &'a SoundFont,
    path: &'a Path,
    bytes: Option<&'a [u8]>,
    samples: Vec<ir::Sample>,
    /// Each sample header read so far: its index in `samples`, or `None` when unplayable.
    sample_index: HashMap<u16, Option<usize>>,
    /// Each group's settings (no zones) and its zones.
    groups: Vec<(ir::Group, Vec<ir::Zone>)>,
    /// Exclusive class numbers, by voice group index.
    classes: Vec<u16>,
    notes: Notes,
    zone_id: u32,
    zone_visits: usize,
    record_visits: usize,
}

impl<'a> Build<'a> {
    fn new(sf: &'a SoundFont, path: &'a Path, bytes: Option<&'a [u8]>) -> Self {
        Self {
            sf,
            path,
            bytes,
            samples: Vec::new(),
            sample_index: HashMap::new(),
            groups: Vec::new(),
            classes: Vec::new(),
            notes: Notes::default(),
            zone_id: 0,
            zone_visits: 0,
            record_visits: 0,
        }
    }

    /// Walks preset or instrument zones: charges record budget, merges zone
    /// modulators (global + local), tracks the optional index-0 global zone,
    /// and invokes `on_target` on each local zone.
    fn walk_zones(
        &mut self,
        zones: &[ZoneRecords<'_>],
        cfg: ZoneWalk<'_>,
        mut on_target: impl FnMut(&mut Self, u16, &Gens, &[Modulator]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut global = Gens::default();
        let mut global_mods: Vec<Modulator> = Vec::new();
        for (i, zone) in zones.iter().enumerate() {
            charge(
                &mut self.record_visits,
                zone.generators.len() + zone.modulators.len(),
                MAX_EXPANDED_RECORDS,
                cfg.record_unit,
            )?;
            if zone.modulators_broken {
                self.notes.add(
                    ir::Impact::Audible,
                    "modulator indices out of bounds",
                    cfg.level,
                );
            }
            let (gens, target) = Gens::read(zone.generators, cfg.terminal, &mut self.notes);
            if cfg.warn_inst_only {
                for g in gens.set().filter(|&g| gens::instrument_only(g)) {
                    self.notes.add(
                        ir::Impact::Cosmetic,
                        "instrument-only generator in a preset zone",
                        gens::name(g),
                    );
                }
            }
            match target {
                Some(id) => {
                    let merged_mods = modulators::merge_zone_mods(&global_mods, zone.modulators);
                    on_target(self, id, &global.over(&gens), &merged_mods)?;
                }
                None if i == 0 => {
                    global = gens;
                    global_mods = modulators::merge_zone_mods(&[], zone.modulators);
                }
                None => self
                    .notes
                    .add(ir::Impact::Cosmetic, cfg.missing_feature, cfg.owner_name),
            }
        }
        Ok(())
    }

    /// The voices of instrument `inst` under the preset generators `preset` and modulators `preset_mods`.
    fn instrument(
        &mut self,
        inst: u16,
        preset: &Gens,
        preset_mods: &[Modulator],
    ) -> Result<(), Error> {
        let sf = self.sf;
        let i = usize::from(inst);
        let real = sf.inst.len().saturating_sub(1);
        let (Some(head), Some(next)) = (sf.inst.get(i), sf.inst.get(i + 1)) else {
            return Err(malformed("pgen", format!("instrument {i} of {real}")));
        };
        if i >= real {
            return Err(malformed("pgen", format!("instrument {i} of {real}")));
        }
        let zones = parser::zones((head.bag, next.bag), &sf.ibag, &sf.igen, &sf.imod, "ibag")?;
        charge(
            &mut self.zone_visits,
            zones.len(),
            MAX_EXPANDED_ZONES,
            "instrument zones",
        )?;
        self.walk_zones(
            &zones,
            ZoneWalk {
                level: "instrument",
                record_unit: "instrument generator and modulator records",
                terminal: gens::SAMPLE_ID,
                missing_feature: "instrument zone without a sample",
                owner_name: &head.name,
                warn_inst_only: false,
            },
            |b, sample_id, merged, imods| {
                b.voice(&head.name, merged, preset, imods, preset_mods, sample_id)
            },
        )
    }

    /// One voice: instrument zone `inst` with the preset's offsets `preset`.
    fn voice(
        &mut self,
        name: &str,
        inst: &Gens,
        preset: &Gens,
        inst_mods: &[Modulator],
        preset_mods: &[Modulator],
        id: u16,
    ) -> Result<(), Error> {
        let v = |g| gens::value(inst, preset, g);
        let (Some(keys), Some(velocities)) = (
            range(inst, preset, gens::KEY_RANGE),
            range(inst, preset, gens::VEL_RANGE),
        ) else {
            return Ok(());
        };
        let Some(sample) = self.sample(id)? else {
            return Ok(());
        };
        let Some(head) = self.sf.samples.get(usize::from(id)) else {
            return Ok(());
        };
        for g in gens::UNSUPPORTED {
            if v(g) != gens::default(g) {
                self.notes.add(
                    ir::Impact::Audible,
                    &format!("generator {}", gens::name(g)),
                    v(g),
                );
            }
        }
        if head.kind & (LEFT | RIGHT) != 0 && v(gens::PAN) == 0 {
            self.notes.add(
                ir::Impact::Cosmetic,
                "stereo half at centre pan",
                &head.name,
            );
        }

        let is_ogg = head.kind & OGG != 0;
        let frames = if is_ogg {
            self.samples
                .get(sample)
                .and_then(|s| i64::try_from(s.frames).ok())
                .unwrap_or(i64::MAX)
        } else {
            i64::from(head.end - head.start)
        };
        let offset = |fine, coarse| i64::from(v(fine)) + 32_768 * i64::from(v(coarse));
        let mut clamp = |at: i64, lo: i64| {
            let held = at.clamp(lo, frames);
            if held != at {
                self.notes
                    .add(ir::Impact::Cosmetic, "sample offset outside its sample", at);
            }
            held as u64
        };
        let start = clamp(offset(gens::START_OFFSET, gens::START_COARSE_OFFSET), 0);
        let end = clamp(
            frames + offset(gens::END_OFFSET, gens::END_COARSE_OFFSET),
            start as i64,
        );
        // Per SF3 spec (FluidSynth RFC), Ogg Vorbis loop_start/loop_end are already
        // frame offsets from 0 of the decoded sample, whereas start/end are byte offsets.
        let (base_loop_start, base_loop_end) = if is_ogg {
            (i64::from(head.loop_start), i64::from(head.loop_end))
        } else {
            (
                i64::from(head.loop_start) - i64::from(head.start),
                i64::from(head.loop_end) - i64::from(head.start),
            )
        };
        let loop_start = clamp(
            base_loop_start + offset(gens::START_LOOP_OFFSET, gens::START_LOOP_COARSE_OFFSET),
            0,
        )
        .clamp(start, end);
        let loop_end = clamp(
            base_loop_end + offset(gens::END_LOOP_OFFSET, gens::END_LOOP_COARSE_OFFSET),
            0,
        )
        .clamp(start, end);
        let loops = match v(gens::SAMPLE_MODES) & 3 {
            mode @ (1 | 3) if loop_end > loop_start => vec![ir::Loop {
                start: loop_start,
                end: loop_end,
                until_release: mode == 3,
                ..ir::Loop::default()
            }],
            1 | 3 => {
                self.notes
                    .add(ir::Impact::Audible, "empty loop", &head.name);
                Vec::new()
            }
            _ => Vec::new(),
        };
        let root = match v(gens::OVERRIDING_ROOT_KEY) {
            k @ 0..=127 => k as u8,
            _ if head.original_pitch <= 127 => head.original_pitch,
            _ => 60,
        };
        let (settings, swing_db) = self.settings(name, &v, inst_mods, preset_mods);
        let zone = ir::Zone {
            id: self.zone_id,
            sample,
            keys,
            velocities,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root,
            tune: f64::from(v(gens::COARSE_TUNE))
                + f64::from(v(gens::FINE_TUNE) + i32::from(head.pitch_correction)) / 100.0,
            volume_db: laws::attenuation_db(v(gens::INITIAL_ATTENUATION)) + swing_db,
            pan: laws::pan(v(gens::PAN)),
            start,
            end,
            start_mod: 0,
            loops,
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };
        self.zone_id += 1;
        match self.groups.iter_mut().find(|(s, _)| *s == settings) {
            Some((_, zones)) => zones.push(zone),
            None => self.groups.push((settings, vec![zone])),
        }
        Ok(())
    }

    /// The group-level settings of a voice: envelopes, oscillators, filter,
    /// routes and exclusive class; and the dB the volume LFO's swing is centred by.
    fn settings(
        &mut self,
        name: &str,
        v: &impl Fn(u16) -> i32,
        inst_mods: &[Modulator],
        preset_mods: &[Modulator],
    ) -> (ir::Group, f32) {
        let ov_vel_vol = modulators::overrides_default(inst_mods, modulators::DEF_VEL_TO_VOL);
        let ov_vel_fc = modulators::overrides_default(inst_mods, modulators::DEF_VEL_TO_FC);
        let ov_cc1_vib = modulators::overrides_default(inst_mods, modulators::DEF_CC1_TO_VIB);
        let ov_pres_vib = modulators::overrides_default(inst_mods, modulators::DEF_PRESSURE_TO_VIB);
        let (mods_need_filter, mods_need_lfo, mods_need_env) =
            modulators::needs_resources(inst_mods, preset_mods);

        let vol_delay = laws::delay(v(gens::DELAY_VOL_ENV));
        let mut g = ir::Group {
            name: name.to_owned(),
            keytrack: f64::from(v(gens::SCALE_TUNING)) / 100.0,
            envelope: ir::Envelope {
                attack: vol_delay + laws::timecents(v(gens::ATTACK_VOL_ENV)),
                lag: vol_delay,
                hold: laws::delay(v(gens::HOLD_VOL_ENV)),
                decay: laws::timecents(v(gens::DECAY_VOL_ENV)),
                sustain: laws::sustain(v(gens::SUSTAIN_VOL_ENV)),
                release: laws::timecents(v(gens::RELEASE_VOL_ENV)),
                release_delay: 0.0,
                attack_shape: 0.0,
                decay_shape: laws::FALL_SHAPE,
                release_shape: laws::FALL_SHAPE,
                floor: 0.0,
                depth: 1.0,
                // ponytail: the SF2 delay still rides attack + lag as before.
                delay: 0.0,
                one_shot: false,
            },
            ..ir::Group::DEFAULT
        };
        if !ov_vel_vol {
            g.mods.push(route(
                "velocity",
                ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 1.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Squared)),
            ));
        }
        g.mods.push(route(
            "pitch wheel",
            ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0)
                .span(BEND_SEMITONES),
        ));

        let (lfo_pitch, lfo_cutoff, lfo_volume) = (
            v(gens::MOD_LFO_TO_PITCH),
            v(gens::MOD_LFO_TO_FILTER_FC),
            v(gens::MOD_LFO_TO_VOLUME),
        );
        let mut swing_db = 0.0;
        let mod_lfo = (lfo_pitch != 0 || lfo_cutoff != 0 || lfo_volume != 0 || mods_need_lfo)
            .then(|| self.lfo(&mut g, v(gens::FREQ_MOD_LFO), v(gens::DELAY_MOD_LFO)));
        if let Some(lfo) = mod_lfo {
            if lfo_pitch != 0 {
                g.mods.push(pitch("mod LFO pitch", lfo, lfo_pitch));
            }
            if lfo_volume != 0 {
                let a = laws::swing_db(lfo_volume);
                swing_db = a;
                g.mods.push(route(
                    "mod LFO volume",
                    ir::ModRoute::new(lfo, ir::ParamAddr::Volume, a.signum())
                        .law(ir::RouteLaw::Gain(ir::Curve::Decibels(2.0 * a.abs()))),
                ));
            }
        }

        // The vibrato LFO, always: the mod wheel and pressure deepen it unless overridden.
        let vib = self.lfo(&mut g, v(gens::FREQ_VIB_LFO), v(gens::DELAY_VIB_LFO));
        if v(gens::VIB_LFO_TO_PITCH) != 0 {
            g.mods
                .push(pitch("vibrato LFO pitch", vib, v(gens::VIB_LFO_TO_PITCH)));
        }
        let wheel = |source| ir::Term {
            input: ir::Transfer {
                source: vib,
                table: vec![-1.0, 1.0],
                ..ir::Transfer::default()
            },
            amount: 1.0,
            factors: vec![ir::Factor {
                input: ir::Transfer {
                    source,
                    ..ir::Transfer::default()
                },
                depth: 1.0,
            }],
        };
        let mut vib_terms = Vec::new();
        if !ov_cc1_vib {
            vib_terms.push(wheel(ir::Source::Controller(1)));
        }
        if !ov_pres_vib {
            vib_terms.push(wheel(ir::Source::Pressure));
        }
        if !vib_terms.is_empty() {
            g.blends.push(ir::Blend {
                base: 0.0,
                terms: vib_terms,
            });
            g.mods.push(route(
                "mod wheel vibrato",
                ir::ModRoute::new(
                    ir::Source::Blend(index(g.blends.len() - 1)),
                    ir::ParamAddr::Pitch,
                    1.0,
                )
                .span(WHEEL_VIBRATO_CENTS / 100.0),
            ));
        }

        // The modulation envelope, when anything reads it.
        let (env_pitch, env_cutoff) = (v(gens::MOD_ENV_TO_PITCH), v(gens::MOD_ENV_TO_FILTER_FC));
        let mod_env = (env_pitch != 0 || env_cutoff != 0 || mods_need_env).then(|| {
            g.envelopes.push(mod_envelope(v));
            ir::Source::Envelope(index(g.envelopes.len() - 1))
        });
        if let (Some(env), true) = (mod_env, env_pitch != 0) {
            g.mods.push(pitch("mod envelope pitch", env, env_pitch));
        }

        // The low-pass, when it is below the top or something moves it.
        let fc = v(gens::INITIAL_FILTER_FC);
        let has_filter = fc < 13_500 || lfo_cutoff != 0 || env_cutoff != 0 || mods_need_filter;
        if has_filter {
            g.inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: laws::cutoff_hz(fc),
                    stages: 1,
                    ladder: None,
                    damping: [laws::damping(v(gens::INITIAL_FILTER_Q)); 3],
                    gain: 1.0,
                    octaves: CUTOFF_OCTAVES,
                    q_octaves: modulators::RESONANCE_Q_OCTAVES,
                    band_2v1: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
            for (label, source, cents) in [
                ("mod LFO cutoff", mod_lfo, lfo_cutoff),
                ("mod envelope cutoff", mod_env, env_cutoff),
            ] {
                if let (Some(source), true) = (source, cents != 0) {
                    g.mods.push(cutoff(label, source, cents as f32));
                }
            }
            if !ov_vel_fc {
                // §8.4.2: velocity below 64 leaves cutoff; from 64 it falls by 2400·(1 − v/127) cents.
                g.shapers.push(ir::Transfer {
                    source: ir::Source::Velocity,
                    table: (0..128)
                        .map(|i| if i < 64 { 0.0 } else { 1.0 - i as f32 / 127.0 })
                        .collect(),
                    ..ir::Transfer::default()
                });
                let shaped = ir::Source::Shaped(index(g.shapers.len() - 1));
                g.mods
                    .push(cutoff("velocity cutoff", shaped, VELOCITY_CUTOFF_CENTS));
            }
        }

        // Custom instrument + preset modulators (SF2 2.01 §8.2 / §9.4).
        if !inst_mods.is_empty() || !preset_mods.is_empty() {
            let mut cx = modulators::ModEmitCx {
                group: &mut g,
                swing_db: &mut swing_db,
                cutoff_octaves: CUTOFF_OCTAVES,
                mod_lfo,
                vib_lfo: vib,
                mod_env,
                has_filter,
                notes: &mut self.notes,
            };
            modulators::apply_custom_modulators(inst_mods, preset_mods, &mut cx);
        }

        if let Ok(class @ 1..) = u16::try_from(v(gens::EXCLUSIVE_CLASS)) {
            let at = self
                .classes
                .iter()
                .position(|&c| c == class)
                .unwrap_or_else(|| {
                    self.classes.push(class);
                    self.classes.len() - 1
                });
            g.voice_group = Some(at);
        }
        (g, swing_db)
    }

    /// A triangle LFO at `freq` cents after `delay` timecents, added to `g`.
    fn lfo(&mut self, g: &mut ir::Group, freq: i32, delay: i32) -> ir::Source {
        let delay_s = laws::delay(delay);
        if delay_s > 0.0 {
            self.notes
                .add(ir::Impact::Cosmetic, "LFO delay as a fade-in", delay);
        }
        g.lfos.push(ir::Lfo {
            wave: ir::Wave::Triangle,
            rate: ir::Rate::Hz(laws::lfo_hz(freq)),
            phase: 0.0,
            fade_ms: delay_s * 1000.0,
            clock: ir::Clock::Voice,
        });
        ir::Source::Lfo(index(g.lfos.len() - 1))
    }

    /// The sample of header `id` (not the terminal one), added on first use;
    /// `None`, reported, when it cannot play.
    fn sample(&mut self, id: u16) -> Result<Option<usize>, Error> {
        if let Some(&known) = self.sample_index.get(&id) {
            return Ok(known);
        }
        let real = self.sf.samples.len().saturating_sub(1);
        let head = self
            .sf
            .samples
            .get(usize::from(id))
            .filter(|_| usize::from(id) < real)
            .ok_or_else(|| malformed("igen", format!("sample {id} of {real}")))?;
        let smpl_bytes = self.sf.smpl.map_or(0, |s| s.len);
        let words = smpl_bytes / 2;
        let playable = if head.kind & ROM != 0 {
            self.notes.add(ir::Impact::Broken, "ROM sample", &head.name);
            None
        } else if head.kind & OGG != 0 {
            // SF3 compressed Ogg Vorbis sample: start/end are byte offsets into `smpl`.
            if head.start >= head.end || u64::from(head.end) > smpl_bytes {
                self.notes.add(
                    ir::Impact::Broken,
                    "sample outside smpl",
                    format!(
                        "{} {}..{} of {smpl_bytes} bytes",
                        head.name, head.start, head.end
                    ),
                );
                None
            } else {
                let offset = self.sf.smpl.map_or(0, |s| s.offset) + u64::from(head.start);
                let byte_len = u64::from(head.end - head.start);
                let probed = if let Some(buf) = self.bytes {
                    let s = usize::try_from(offset).ok();
                    let e = offset
                        .checked_add(byte_len)
                        .and_then(|end| usize::try_from(end).ok());
                    match (s, e) {
                        (Some(s), Some(e)) => buf
                            .get(s..e)
                            .and_then(|slice| kontra_format::header::probe_bytes(slice).ok()),
                        _ => None,
                    }
                } else {
                    kontra_format::header::probe_region(self.path, offset, Some(byte_len)).ok()
                };
                if let Some(hdr) =
                    probed.filter(|h| h.frames > 0 && h.channels > 0 && h.sample_rate > 0)
                {
                    let rate = if head.rate == 0 {
                        hdr.sample_rate.max(MIN_PRACTICAL_RATE)
                    } else {
                        head.rate
                    };
                    let channels = u8::try_from(hdr.channels).unwrap_or(1);
                    self.samples.push(ir::Sample {
                        name: head.name.clone(),
                        file: kontra_format::moved(self.path),
                        offset,
                        len: Some(byte_len),
                        channels,
                        frames: hdr.frames,
                        rate,
                        keystream: None,
                        raw: None,
                    });
                    Some(self.samples.len() - 1)
                } else {
                    self.notes.add(
                        ir::Impact::Broken,
                        "SF3 compressed sample",
                        format!("{}: unreadable Ogg Vorbis stream", head.name),
                    );
                    None
                }
            }
        } else if head.start >= head.end || u64::from(head.end) > words {
            self.notes.add(
                ir::Impact::Broken,
                "sample outside smpl",
                format!("{} {}..{} of {words}", head.name, head.start, head.end),
            );
            None
        } else {
            let rate = if head.rate == 0 {
                self.notes.add(
                    ir::Impact::Audible,
                    "sample rate 0",
                    format!("{}: used {MIN_PRACTICAL_RATE} Hz", head.name),
                );
                MIN_PRACTICAL_RATE
            } else {
                head.rate
            };
            let offset = self.sf.smpl.map_or(0, |s| s.offset) + 2 * u64::from(head.start);
            let frames = u64::from(head.end - head.start);
            self.samples.push(ir::Sample {
                name: head.name.clone(),
                file: kontra_format::moved(self.path),
                offset,
                len: Some(2 * frames),
                channels: 1,
                frames,
                rate,
                keystream: None,
                raw: Some(ir::RawPcm::I16Le),
            });
            Some(self.samples.len() - 1)
        };
        self.sample_index.insert(id, playable);
        Ok(playable)
    }

    fn finish(self, name: String) -> ir::Instrument {
        let mut out = ir::Instrument {
            name,
            source_path: Some(self.path.to_path_buf()),
            samples: self.samples,
            groups: self
                .groups
                .into_iter()
                .map(|(settings, zones)| ir::Group { zones, ..settings })
                .collect(),
            voice_groups: vec![EXCLUSIVE; self.classes.len()],
            output: ir::Output {
                controllers: Some(OUTPUT_CONTROLLERS),
                ..ir::Output::UNITY
            },
            diagnostics: self.notes.finish(),
            ..ir::Instrument::DEFAULT
        };
        out.diagnostics.extend(ir::validate(&out));
        out
    }
}

pub(crate) fn charge(
    used: &mut usize,
    amount: usize,
    limit: usize,
    unit: &'static str,
) -> Result<(), Error> {
    if amount > limit - *used {
        return Err(Error::ExpansionLimit { limit, unit });
    }
    *used += amount;
    Ok(())
}

/// A key or velocity range: the instrument zone's within the preset zone's (§9.4).
fn range(inst: &Gens, preset: &Gens, g: u16) -> Option<std::ops::RangeInclusive<u8>> {
    let (a, b) = inst.range(g).unwrap_or((0, 127));
    let (c, d) = preset.range(g).unwrap_or((0, 127));
    let (lo, hi) = (a.max(c), b.min(d).min(127));
    (lo <= hi).then_some(lo..=hi)
}

/// The modulation envelope (gens 25–30): delay, attack, hold, decay to sustain, release.
fn mod_envelope(v: &impl Fn(u16) -> i32) -> ir::Breakpoints {
    let point = |s: f32, level| ir::Breakpoint {
        ms: s * 1000.0,
        level,
        curve: 0.0,
    };
    let sustain = laws::mod_sustain(v(gens::SUSTAIN_MOD_ENV));
    let mut points = Vec::new();
    let delay = laws::delay(v(gens::DELAY_MOD_ENV));
    if delay > 0.0 {
        points.push(point(delay, 0.0));
    }
    points.push(point(laws::timecents(v(gens::ATTACK_MOD_ENV)), 1.0));
    let hold = laws::delay(v(gens::HOLD_MOD_ENV));
    if hold > 0.0 {
        points.push(point(hold, 1.0));
    }
    // Decay and release times are for a full 1 → 0 fall (§8.1.2).
    points.push(point(
        laws::timecents(v(gens::DECAY_MOD_ENV)) * (1.0 - sustain),
        sustain,
    ));
    let sustain_at = points.len() - 1;
    points.push(point(laws::timecents(v(gens::RELEASE_MOD_ENV)), 0.0));
    ir::Breakpoints {
        start: 0.0,
        points,
        sustain: Some(sustain_at),
        loop_from: None,
        stages: false,
    }
}

fn route(name: &str, route: ir::ModRoute) -> ir::Mod {
    ir::Mod {
        name: name.to_owned(),
        slot: 0,
        target: 0,
        bypass: false,
        route,
    }
}

fn pitch(name: &str, source: ir::Source, cents: i32) -> ir::Mod {
    route(
        name,
        ir::ModRoute::new(source, ir::ParamAddr::Pitch, 1.0).span(laws::semitones(cents)),
    )
}

/// A cutoff route of `cents` from `source` on the group's filter (insert 0).
fn cutoff(name: &str, source: ir::Source, cents: f32) -> ir::Mod {
    route(
        name,
        ir::ModRoute::new(
            source,
            ir::ParamAddr::FilterCutoff { insert: 0 },
            cents / 1200.0 / CUTOFF_OCTAVES,
        ),
    )
}

/// A group list index as a source index (a group holds a handful).
fn index(i: usize) -> u8 {
    u8::try_from(i).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn finish_reports_invalid_references() {
        let sf = SoundFont {
            name: String::new(),
            version: (2, 1),
            smpl: None,
            sm24: None,
            presets: Vec::new(),
            pbag: Vec::new(),
            pmod: Vec::new(),
            pgen: Vec::new(),
            inst: Vec::new(),
            ibag: Vec::new(),
            imod: Vec::new(),
            igen: Vec::new(),
            samples: Vec::new(),
        };
        let zone = ir::Zone {
            id: 0,
            sample: 9,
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
            end: 1000,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };
        let mut build = Build::new(&sf, Path::new("t.sf2"), None);
        build.groups.push((ir::Group::DEFAULT, vec![zone]));
        let out = build.finish("t".into());
        let features: Vec<_> = out.diagnostics.iter().map(|d| d.feature.as_str()).collect();
        assert!(
            features.contains(&"ir.zone.sample_out_of_bounds"),
            "{features:?}"
        );
    }
}
