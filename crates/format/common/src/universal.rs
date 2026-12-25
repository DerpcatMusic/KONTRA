//! Universal axiomatic format-translation primitives for `kontra-ir`.
//!
//! Lets any multisampler format translator (orchestral multi-mic players,
//! adaptive-legato engines, drum bleed/hi-hat engines, fretboard string
//! engines, or native `.kontra` instruments) map onto `kontra_ir::Instrument`
//! in a few declarative lines without duplicating IR wiring.

use kontra_ir as ir;

/// One microphone channel (close, mid, main, overhead, room, surround) with
/// optional bleed sends into higher-indexed sibling buses.
#[derive(Debug, Clone, PartialEq)]
pub struct MicChannel {
    pub name: String,
    pub volume_db: f32,
    pub pan: f32,
    pub to_main: bool,
    /// `(target_mic_index, bleed_gain_db, post_fader)` for drum/orchestral bleed matrices.
    pub bleed_sends: Vec<(usize, f32, bool)>,
}

/// Declarative multi-mic & bleed bus matrix compiling directly into `ir::Bus`
/// and `ir::BusSend` entries.
#[derive(Debug, Default, Clone)]
pub struct MicMatrix {
    channels: Vec<MicChannel>,
}

impl MicMatrix {
    /// Adds a mic position and returns its bus index.
    pub fn add(
        &mut self,
        name: impl Into<String>,
        volume_db: f32,
        pan: f32,
        to_main: bool,
    ) -> usize {
        let idx = self.channels.len();
        self.channels.push(MicChannel {
            name: name.into(),
            volume_db,
            pan,
            to_main,
            bleed_sends: Vec::new(),
        });
        idx
    }

    /// Adds a bleed route from `source_mic` into a later `target_mic` (`target_mic > source_mic`) at `gain_db`.
    pub fn add_bleed(
        &mut self,
        source_mic: usize,
        target_mic: usize,
        gain_db: f32,
        post_fader: bool,
    ) {
        if target_mic > source_mic
            && let Some(ch) = self.channels.get_mut(source_mic)
        {
            ch.bleed_sends.push((target_mic, gain_db, post_fader));
        }
    }

    /// Compiles all mic positions and bleed sends directly into `ir::Bus` records.
    #[must_use]
    pub fn build_buses(&self) -> Vec<ir::Bus> {
        self.channels
            .iter()
            .map(|ch| {
                let mut bus = ir::Bus::new(ch.name.clone());
                bus.volume_db = ch.volume_db;
                bus.pan = ch.pan;
                bus.to_main = ch.to_main;
                bus.sends = ch
                    .bleed_sends
                    .iter()
                    .map(|&(target, db, post_fader)| ir::BusSend {
                        bus: target,
                        level: 10.0f32.powf(db / 20.0),
                        post_fader,
                        ..ir::BusSend::DEFAULT
                    })
                    .collect();
                bus
            })
            .collect()
    }
}

/// Selection condition for an articulation (keyswitch, CC range, or round-robin).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArticulationTrigger {
    Keyswitch(u8),
    KeyswitchRange(u8, u8),
    Controller { cc: u8, lo: u8, hi: u8 },
}

/// Declarative articulation & dynamic-crossfade rule builder.
#[derive(Debug, Default, Clone)]
pub struct ArticulationMatrix {
    entries: Vec<(String, ArticulationTrigger, ir::Trigger, Option<u8>)>,
}

impl ArticulationMatrix {
    /// Registers an articulation with its trigger, playback mode (Attack / Legato / Release),
    /// and optional round-robin cycle length.
    pub fn add(
        &mut self,
        name: impl Into<String>,
        trigger: ArticulationTrigger,
        mode: ir::Trigger,
        rr_length: Option<u8>,
    ) {
        self.entries.push((name.into(), trigger, mode, rr_length));
    }

    /// Builds `ir::StartRule` chains for entry `index` and optional round-robin step `rr_pos` (1-based).
    #[must_use]
    pub fn start_rules(&self, index: usize, rr_pos: u8) -> Vec<(ir::Join, ir::StartRule)> {
        let Some((_, trigger, _, rr_len)) = self.entries.get(index) else {
            return Vec::new();
        };
        let mut rules = Vec::new();
        let primary = match *trigger {
            ArticulationTrigger::Keyswitch(k) => ir::StartRule::Keyswitch { range: k..=k },
            ArticulationTrigger::KeyswitchRange(lo, hi) => {
                ir::StartRule::Keyswitch { range: lo..=hi }
            }
            ArticulationTrigger::Controller { cc, lo, hi } => {
                ir::StartRule::Controller { cc, range: lo..=hi }
            }
        };
        rules.push((ir::Join::And, primary));
        if let Some(length) = *rr_len
            && length > 1
        {
            rules.push((
                ir::Join::And,
                ir::StartRule::RoundRobin {
                    scope: ir::RrScope::Key,
                    position: rr_pos.saturating_sub(1).min(length - 1),
                    length,
                    random: false,
                    no_repeat: true,
                    release_redraws: false,
                },
            ));
        }
        rules
    }

    /// Generates equal-power CC crossfade zones (e.g. CC1 orchestral dynamics or
    /// CC4 continuous hi-hat openness) across `layers` evenly spaced layers.
    #[must_use]
    pub fn cc_crossfade(cc: u8, layer: usize, layers: usize) -> Vec<ir::Crossfade> {
        if layers <= 1 {
            return Vec::new();
        }
        let span = 127usize / (layers - 1);
        let center = (layer * span).min(127) as i16;
        let fade_in = if layer > 0 {
            let prev = ((layer - 1) * span).min(127) as i16;
            Some((prev, center))
        } else {
            None
        };
        let fade_out = if layer + 1 < layers {
            let next = ((layer + 1) * span).min(127) as i16;
            Some((center, next))
        } else {
            None
        };
        vec![ir::Crossfade {
            control: ir::CrossfadeControl::Cc(cc),
            fade_in,
            fade_out,
            law: ir::CrossfadeLaw::EqualPower,
        }]
    }
}

/// Declarative choke / mute-group & fretboard string-exclusivity builder
/// compiling directly onto `ir::VoiceGroup`.
#[derive(Debug, Default, Clone)]
pub struct ExclusivityMatrix {
    groups: Vec<ir::VoiceGroup>,
}

impl ExclusivityMatrix {
    /// Adds a drum choke group (e.g. closed hi-hat choking open hi-hat, cymbal mute).
    pub fn add_choke(&mut self, fade_ms: f32) -> usize {
        let idx = self.groups.len();
        self.groups.push(ir::VoiceGroup {
            voices: 1,
            steal: ir::Steal::Oldest,
            prefer_released: true,
            fade_ms: fade_ms.max(1.0),
            exclusive: Some(1),
            per_note: false,
            legato: false,
            returns: false,
            per_key: None,
            quieter_only: false,
            release: false,
        });
        idx
    }

    /// Adds `string_count` monophonic-per-string voice groups for plucked/fretted
    /// instruments (e.g. 6-string guitar or 4/5-string bass with hammer-on/pull-off legato).
    pub fn add_fretboard_strings(&mut self, string_count: usize, fade_ms: f32) -> Vec<usize> {
        (0..string_count)
            .map(|_| {
                let idx = self.groups.len();
                self.groups.push(ir::VoiceGroup {
                    voices: 1,
                    steal: ir::Steal::Oldest,
                    prefer_released: true,
                    fade_ms: fade_ms.max(2.0),
                    exclusive: Some(1),
                    per_note: false,
                    legato: true,
                    returns: true,
                    per_key: None,
                    quieter_only: false,
                    release: false,
                });
                idx
            })
            .collect()
    }

    /// Consumes the matrix and returns `ir::VoiceGroup` definitions for `ir::Instrument::voice_groups`.
    #[must_use]
    pub fn into_voice_groups(self) -> Vec<ir::VoiceGroup> {
        self.groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orchestral_multi_mic_and_adaptive_legato_maps_cleanly_to_ir() {
        let mut mics = MicMatrix::default();
        let close = mics.add("Close", 0.0, 0.0, true);
        let main = mics.add("Main", -2.0, 0.0, true);
        let surr = mics.add("Surround", -6.0, 0.0, true);
        mics.add_bleed(close, main, -18.0, true);
        let buses = mics.build_buses();
        assert_eq!(buses.len(), 3);
        assert_eq!(buses.first().map(|b| b.sends.len()), Some(1));
        assert_eq!(surr, 2);

        let mut arts = ArticulationMatrix::default();
        arts.add(
            "Sustain Legato",
            ArticulationTrigger::Keyswitch(24),
            ir::Trigger::Legato,
            Some(4),
        );
        let rules = arts.start_rules(0, 2);
        assert_eq!(rules.len(), 2);
        let xf = ArticulationMatrix::cc_crossfade(1, 1, 3);
        assert_eq!(xf.len(), 1);
    }

    #[test]
    fn drum_choke_hihat_and_six_string_fretboard_map_to_voice_groups() {
        let mut excl = ExclusivityMatrix::default();
        let hihat_choke = excl.add_choke(15.0);
        let strings = excl.add_fretboard_strings(6, 8.0);
        assert_eq!(hihat_choke, 0);
        assert_eq!(strings, vec![1, 2, 3, 4, 5, 6]);
        let vgs = excl.into_voice_groups();
        assert_eq!(vgs.len(), 7);
        assert!(
            vgs.get(1)
                .is_some_and(|g| g.legato && g.exclusive.is_some())
        );

        let hh_xf = ArticulationMatrix::cc_crossfade(4, 2, 5);
        assert_eq!(hh_xf.len(), 1);
    }

    #[test]
    fn all_three_reference_blueprints_pass_ir_validate() {
        let make_base = |name: &str,
                         buses: Vec<ir::Bus>,
                         vgs: Vec<ir::VoiceGroup>,
                         rules: Vec<(ir::Join, ir::StartRule)>,
                         xfs: Vec<ir::Crossfade>,
                         trigger: ir::Trigger| {
            let mut zb = crate::builder::ZoneBuilder::new(0, 48_000)
                .keys(36..=84)
                .velocities(1..=127)
                .root(60);
            for xf in xfs {
                zb = zb.crossfade(xf);
            }
            let mut group = crate::builder::GroupBuilder::new("Main").build();
            group.trigger = trigger;
            group.start = rules;
            group.bus = 0;
            group.voice_group = (!vgs.is_empty()).then_some(0);
            group.zones.push(zb.build());
            let mut inst =
                crate::builder::InstrumentBuilder::new(name).build(crate::Notes::default());
            inst.buses = buses;
            inst.voice_groups = vgs;
            inst.samples.push(ir::Sample {
                name: "sample.wav".to_owned(),
                file: std::path::PathBuf::from("sample.wav"),
                offset: 0,
                len: None,
                channels: 2,
                frames: 48_000,
                rate: 48_000,
                keystream: None,
                raw: None,
            });
            inst.groups.push(group);
            inst
        };

        // 1. Orchestral 5-Mic + Adaptive Legato + CC1 Crossfade (Opus / SINE style)
        let mut mics = MicMatrix::default();
        let close = mics.add("Close", 0.0, 0.0, true);
        let mid = mics.add("Mid", -1.5, 0.0, true);
        let main = mics.add("Main", -2.0, 0.0, true);
        let _surr = mics.add("Surround", -6.0, 0.0, true);
        let _stage = mics.add("Stage", -4.0, 0.0, true);
        mics.add_bleed(close, mid, -24.0, true);
        mics.add_bleed(mid, main, -18.0, true);
        let mut arts = ArticulationMatrix::default();
        arts.add(
            "Legato",
            ArticulationTrigger::Keyswitch(24),
            ir::Trigger::Legato,
            Some(4),
        );
        let orch = make_base(
            "Orchestral 5-Mic",
            mics.build_buses(),
            Vec::new(),
            arts.start_rules(0, 1),
            ArticulationMatrix::cc_crossfade(1, 1, 4),
            ir::Trigger::Legato,
        );
        assert!(
            ir::validate(&orch).is_empty(),
            "orchestral blueprint errors: {:?}",
            ir::validate(&orch)
        );

        // 2. Drum Kit Bleed + CC4 Hi-Hat + Choke (SD3 style)
        let mut dmics = MicMatrix::default();
        let hh = dmics.add("HiHat", 0.0, -0.3, true);
        let oh = dmics.add("Overhead", -2.0, 0.0, true);
        let room = dmics.add("Room", -5.0, 0.0, true);
        dmics.add_bleed(hh, oh, -12.0, true);
        dmics.add_bleed(hh, room, -18.0, true);
        let mut dexcl = ExclusivityMatrix::default();
        let _choke = dexcl.add_choke(12.0);
        let drums = make_base(
            "Drum Kit Bleed",
            dmics.build_buses(),
            dexcl.into_voice_groups(),
            Vec::new(),
            ArticulationMatrix::cc_crossfade(4, 2, 5),
            ir::Trigger::Attack,
        );
        assert!(
            ir::validate(&drums).is_empty(),
            "drum blueprint errors: {:?}",
            ir::validate(&drums)
        );

        // 3. 6-String Fretboard Legato Guitar (Ample style)
        let mut gexcl = ExclusivityMatrix::default();
        let _strings = gexcl.add_fretboard_strings(6, 6.0);
        let mut garts = ArticulationMatrix::default();
        garts.add(
            "Sustain",
            ArticulationTrigger::Keyswitch(12),
            ir::Trigger::Attack,
            Some(2),
        );
        let guitar = make_base(
            "6-String Guitar",
            Vec::new(),
            gexcl.into_voice_groups(),
            garts.start_rules(0, 1),
            Vec::new(),
            ir::Trigger::Attack,
        );
        assert!(
            ir::validate(&guitar).is_empty(),
            "guitar blueprint errors: {:?}",
            ir::validate(&guitar)
        );
    }
}
