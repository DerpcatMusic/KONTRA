//! Kit + takes → [`ir::Instrument`] (plan step 4; laws B9–B17 of
//! `docs/specs/toontrack-format.md`).
//!
//! - One bus per mic channel (a stereo pair is one bus) with the preset's
//!   level, pan, polarity, mute, solo and effect slots ([`crate::fx`]); SD
//!   bus pairs a route or send reaches become buses fed by bus sends, each
//!   after every bus feeding it. `output 0`/`1` (the main pair) give the
//!   instrument's fader, pan and main effects.
//! - One group per (pad, mic, layer) the pad sounds in, on that mic's bus.
//!   Layers are soft, main or hard ([`laws::regions`]), capped by `laylim`,
//!   and answer the velocities of the knee table ([`laws::spans`]). A
//!   layer's zones are its takes; the layer cycles them in turn or at random
//!   without repeating (`cycle H`). Every mic group of a layer has the same
//!   zones and rule, so a hit draws the same take in every mic.
//! - `velvol` pads scale level by velocity through a per-layer table
//!   ([`laws::velocity_gain`]).
//! - Bleed: a pad in a mic that is not its own takes the channel's
//!   `leakvol`, and starts no voice there when that is 0 (`nobleed`);
//!   `leakvolume` sets a pad's level per mic, `phasemic` flips it.
//! - Fades: a note-off fades the pad's hits linearly over `fadetime`
//!   (longer in ambience mics), `fadestart 1` cuts each hit to it.
//! - Chokes from the padconf's groups ([`crate::chokes`]), `maxpoly` as group
//!   polyphony, hi-hat (and other) controller distributions as
//!   `StartRule::Controller` groups on the trigger pad's notes.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::ops::RangeInclusive;
use std::path::PathBuf;

use kontra_format::Notes;
use kontra_ir as ir;

use crate::bank::{Bank, Head, Take};
use crate::chokes;
use crate::config::{Channel, PadLaws, Route, Send, Usage};
use crate::fx;
use crate::kit::{Kit, KitPad};
use crate::laws;
use crate::stats::{StatLayer, StatTake, Stats};

/// The MIDI controller a Toontrack hi-hat controller input plays on: MIDI CC
/// `c` routes to internal note `128 + c`, so `hatsCtrl` (`132`) is CC 4 `[ref]`.
pub const HAT_CC: u8 = 4;

/// Voices the instrument may sound at once.
pub const VOICES: u16 = 512;

/// The library's takes: its `soundstats` and its banks' indexes.
#[derive(Clone, Debug, Default)]
pub struct Sound {
    pub stats: Stats,
    pub banks: Vec<(PathBuf, Bank)>,
}

/// A hit's takes on one bank mic.
struct MicTakes<'a> {
    bank: usize,
    mic: &'a str,
    takes: &'a [Take],
}

impl Sound {
    /// A hit's takes per mic. A mic a later bank repeats is skipped: in
    /// SL-Avatar all 79 repeated takes are byte-identical to the first.
    fn takes_of(&self, hit: &str) -> Vec<MicTakes<'_>> {
        let mut out: Vec<MicTakes<'_>> = Vec::new();
        for (b, (_, bank)) in self.banks.iter().enumerate() {
            for h in bank.hits.iter().filter(|h| h.name == hit) {
                for m in &h.mics {
                    if let Some(mic) = bank.mics.get(usize::from(m.mic))
                        && !out.iter().any(|o| o.mic == mic)
                    {
                        out.push(MicTakes {
                            bank: b,
                            mic,
                            takes: &m.takes,
                        });
                    }
                }
            }
        }
        out
    }
}

/// Reads a take's head: (bank index, take).
pub type HeadReader<'h> = dyn FnMut(usize, &Take) -> io::Result<Head> + 'h;

struct Builder<'a, 'h> {
    kit: &'a Kit,
    sound: &'a Sound,
    head: &'h mut HeadReader<'h>,
    notes: &'h mut Notes,
    inst: ir::Instrument,
    mics: Vec<String>,
    samples: BTreeMap<(usize, u64), usize>,
    bus_of: BTreeMap<String, usize>,
    chokes: chokes::Chokes,
    release_groups: BTreeMap<String, u32>,
    next_zone: u32,
}

/// Translates `kit`, its takes in `sound`.
pub fn translate<'h>(
    kit: &Kit,
    sound: &Sound,
    head: &'h mut HeadReader<'h>,
    notes: &'h mut Notes,
) -> ir::Instrument {
    let pads: BTreeSet<String> = kit.pads.iter().map(|p| p.name.clone()).collect();
    let mut b = Builder {
        kit,
        sound,
        head,
        notes,
        inst: ir::Instrument {
            voices: VOICES,
            ..ir::Instrument::DEFAULT
        },
        mics: Vec::new(),
        samples: BTreeMap::new(),
        bus_of: BTreeMap::new(),
        chokes: chokes::build(&kit.groups, &pads),
        release_groups: BTreeMap::new(),
        next_zone: 0,
    };
    b.report_kit();
    b.mics = b.mic_names();
    b.buses();
    b.inst.voice_groups.clone_from(&b.chokes.voice_groups);
    for pad in &kit.pads {
        if pad.hit.is_some() && pad.laws.nosound != Some(true) {
            b.pad(pad, pad, &pad.notes, None);
        }
    }
    b.distributions();
    if let Some(v) = kit.mastervol {
        b.inst.output.volume_db = laws::db(v);
    }
    b.master();
    b.inst
}

impl<'a> Builder<'a, '_> {
    fn report_kit(&mut self) {
        for m in &self.kit.missing {
            self.notes.add(
                ir::Impact::Broken,
                "kit entry names nothing in the library",
                m,
            );
        }
        for (context, key, line) in &self.kit.unknown.0 {
            self.notes.add(
                ir::Impact::Latent,
                "unknown config key",
                format!("{context}: {key} (line {line})"),
            );
        }
        if self.chokes.extra_pairs > 0 {
            self.notes.add(
                ir::Impact::Audible,
                "choke graph approximated",
                format!(
                    "{} pad pairs choke that the library leaves ringing",
                    self.chokes.extra_pairs
                ),
            );
        }
    }

    /// The bank mics in stats order (a stereo pair once, by its left name).
    fn mic_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for (_, bank) in &self.sound.banks {
            for m in &bank.mics {
                if !names.contains(m) {
                    names.push(m.clone());
                }
            }
        }
        let order = |n: &String| self.sound.stats.mics.iter().position(|m| m == n);
        names.sort_by_key(|n| order(n).unwrap_or(usize::MAX));
        names
    }

    /// The preset's channel for mic `name` (or the library's `micconf`).
    fn channel(&self, name: &str) -> Option<Channel> {
        if let Some(ch) = self.kit.mixer.channels.iter().find(|c| c.name == name) {
            return Some(ch.clone());
        }
        let mic = self.kit.mics.iter().find(|m| m.name == name)?;
        Some(Channel {
            name: name.to_owned(),
            pan: mic.pan,
            volume: mic.volume,
            phasereverse: false,
            mute: false,
            solo: false,
            nobleed: mic.nobleed,
            leakvol: 1.0,
            xtrafade: 0.0,
            route: None,
            effects: Vec::new(),
            sends: Vec::new(),
            other: Vec::new(),
        })
    }

    fn buses(&mut self) {
        let mut feeds: Vec<(usize, Channel)> = Vec::new();
        for name in self.mics.clone() {
            let left = self.channel(&name);
            let right = self.channel(&format!("{name}R"));
            let mut bus = ir::Bus::new(name.clone());
            if let Some(l) = &left {
                self.strip(&mut bus, l, right.as_ref());
                feeds.push((self.inst.buses.len(), l.clone()));
            }
            self.bus_of.insert(name, self.inst.buses.len());
            self.inst.buses.push(bus);
        }
        self.sd_busses(&feeds);
    }

    /// A channel's level, pan, effects and polarity on `bus`; `right` is
    /// the other half of a stereo pair (its mean level, the balance the two
    /// pans leave).
    fn strip(&mut self, bus: &mut ir::Bus, l: &Channel, right: Option<&Channel>) {
        let (volume, pan) = match right {
            Some(r) => ((l.volume + r.volume) / 2.0, (l.pan + r.pan) - 1.0),
            None => (l.volume, l.pan * 2.0 - 1.0),
        };
        bus.volume_db = laws::db(volume);
        bus.pan = pan.clamp(-1.0, 1.0) as f32;
        bus.muted = l.mute;
        bus.solo = l.solo;
        for slot in &l.effects {
            let Some((effect, note)) = fx::effect(slot) else {
                continue;
            };
            let at = usize::try_from(slot.slot).unwrap_or(usize::MAX).min(63);
            if bus.inserts.len() <= at {
                bus.inserts.resize(at + 1, None);
            }
            let placeholder = matches!(
                effect.kind,
                ir::EffectKind::Other | ir::EffectKind::OtherWet
            );
            if let Some(slot) = bus.inserts.get_mut(at) {
                *slot = Some(effect);
            }
            if let Some(note) = note {
                let impact = if placeholder {
                    ir::Impact::Audible
                } else {
                    ir::Impact::Cosmetic
                };
                self.notes.add(
                    impact,
                    if placeholder {
                        "mixer effect placeholder"
                    } else {
                        "mixer effect approximated"
                    },
                    format!("{}: {note}", l.name),
                );
            }
        }
        if l.phasereverse {
            bus.inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Invert {
                    phase: true,
                    swap: false,
                },
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
        }
        for o in &l.other {
            self.notes.add(
                ir::Impact::Audible,
                &format!("mixer {} not carried", o.key()),
                &l.name,
            );
        }
    }

    /// The main output pair (`output 0` left, `output 1` right): its level,
    /// pan and polarity on the instrument's fader, its effects as the main
    /// rack every bus on the main output plays through.
    fn master(&mut self) {
        let outputs = &self.kit.mixer.outputs;
        let half = |n: u32| {
            outputs
                .iter()
                .find(|(i, _)| *i == n)
                .map(|(_, c)| c.clone())
        };
        let Some(left) = half(0) else {
            return;
        };
        let mut bus = ir::Bus::new("Master");
        self.strip(&mut bus, &left, half(1).as_ref());
        self.inst.main = bus.inserts;
        self.inst.output.volume_db += bus.volume_db;
        self.inst.output.pan = bus.pan;
        if bus.muted {
            // The instrument's fader has no mute of its own.
            self.inst.output.volume_db = SILENT_DB;
            self.notes
                .add(ir::Impact::Audible, "master output muted", "output 0");
        }
    }

    /// SD buses (B17) come in mono halves, `2p` left and `2p + 1` right, and
    /// a route or send names pair `p` (`route buss p`, older `route 16 + p`,
    /// `send p`). Each pair a route or send reaches and the preset holds
    /// becomes one bus, after every bus that feeds it (sends only reach
    /// later buses); `feeds` are the mic buses and their channels.
    fn sd_busses(&mut self, feeds: &[(usize, Channel)]) {
        let busses = &self.kit.mixer.busses;
        let half = |n: u32| busses.iter().find(|(i, _)| *i == n).map(|(_, c)| c.clone());
        let next = |p: u32| half(2 * p).map(|c| targets(&c)).unwrap_or_default();
        let roots: BTreeSet<u32> = feeds.iter().flat_map(|(_, c)| targets(c)).collect();
        let order = feed_order(&roots, next);
        let mut made: BTreeMap<u32, usize> = BTreeMap::new();
        let mut pair_feeds: Vec<(usize, Channel)> = Vec::new();
        for &p in &order.pairs {
            let Some(left) = half(2 * p) else {
                self.notes.add(
                    ir::Impact::Audible,
                    "mixer route to a missing bus",
                    format!("bus {} is not in the preset", p + 1),
                );
                continue;
            };
            let mut bus = ir::Bus::new(format!("Bus {}", p + 1));
            self.strip(&mut bus, &left, half(2 * p + 1).as_ref());
            pair_feeds.push((self.inst.buses.len(), left));
            made.insert(p, self.inst.buses.len());
            self.inst.buses.push(bus);
        }
        for p in order.loops {
            self.notes.add(
                ir::Impact::Audible,
                "mixer bus loop",
                format!("bus {} feeds a bus that feeds it", p + 1),
            );
        }
        let mut bleed: Vec<String> = Vec::new();
        for (from, ch) in feeds.iter().chain(&pair_feeds) {
            self.route(*from, ch, &made);
            if !bleed_sends_match(ch) {
                bleed.push(ch.name.clone());
            }
        }
        if !bleed.is_empty() {
            self.notes.add(
                ir::Impact::Audible,
                "mixer bleed sends approximated",
                format!(
                    "{}: their bleed takes the channel's own sends",
                    bleed.join(", ")
                ),
            );
        }
    }

    /// `ch`'s route and sends from bus `from` onto the pair buses `made`.
    fn route(&mut self, from: usize, ch: &Channel, made: &BTreeMap<u32, usize>) {
        let mut sends: Vec<ir::BusSend> = Vec::new();
        let mut to_main = true;
        let mut output = 0;
        match ch.route {
            Some(r) if r.buss().is_some() => {
                to_main = false;
                if let Some(&to) = r.buss().and_then(|n| made.get(&n)) {
                    sends.push(ir::BusSend {
                        bus: to,
                        level: 1.0,
                        post_fader: true,
                    });
                }
            }
            Some(r) => match r.output() {
                Some(n) if n < 0 => to_main = false,
                // Outputs are mono halves: `2s` and `2s + 1` are stem `s`.
                Some(n) => output = u8::try_from(n / 2).unwrap_or(u8::MAX),
                None => {}
            },
            None => {}
        }
        for s in ch.sends.iter().filter(|s| plays(s) && !s.second) {
            if let Some(&to) = made.get(&s.pair) {
                sends.push(ir::BusSend {
                    bus: to,
                    level: s.volume as f32,
                    post_fader: !s.pre_fader,
                });
            }
        }
        let Some(src) = self.inst.buses.get_mut(from) else {
            return;
        };
        src.to_main = to_main;
        src.output = output;
        for send in sends {
            if send.bus > from {
                src.sends.push(send);
            } else {
                self.notes.add(
                    ir::Impact::Audible,
                    "mixer send to an earlier bus",
                    format!("{} → bus {}", ch.name, send.bus),
                );
            }
        }
    }

    /// The groups of `pad` on `keys`, sounding `sound`'s takes; `extra` is a
    /// further start rule (a controller range). One group per (mic, layer):
    /// each layer cycles its own takes (B12), every mic of a layer in
    /// lockstep.
    fn pad(&mut self, pad: &KitPad, sound: &KitPad, keys: &[u8], extra: Option<ir::StartRule>) {
        if keys.is_empty() {
            self.notes
                .add(ir::Impact::Latent, "pad no note reaches", &pad.name);
            return;
        }
        let (kit, src) = (self.kit, self.sound);
        let Some((hit, mut layers)) = layers_of(src, kit, self.notes, sound) else {
            self.notes.add(
                ir::Impact::Broken,
                "pad without takes",
                format!("{} ({})", sound.name, sound.hit.as_deref().unwrap_or("")),
            );
            return;
        };
        let law = &sound.laws;
        let position = kit.positions.get(sound.position);
        // Layers in letter order, softest first (B10).
        layers.sort_by_key(|l| l.layer);
        let letters: Vec<u8> = layers.iter().map(|l| l.layer).collect();
        let regions = laws::regions(&letters);
        let kit_cap = position.and_then(|p| p.laylim.as_deref());
        let kept: Vec<Layer<'_>> = layers
            .iter()
            .zip(&regions)
            .filter_map(|(l, &region)| {
                let mut takes: Vec<&StatTake> = l.takes.iter().collect();
                takes.sort_by_key(|t| t.rr);
                if let Some(cap) = laws::cap(law.laylim.as_deref(), kit_cap, region) {
                    takes.truncate(cap);
                }
                (!takes.is_empty()).then_some(Layer {
                    letter: l.layer,
                    region,
                    takes,
                })
            })
            .collect();
        if kept.is_empty() {
            self.notes.add(
                ir::Impact::Latent,
                "pad unloaded by its layer limits",
                &pad.name,
            );
            return;
        }
        let kept_regions: Vec<laws::Region> = kept.iter().map(|l| l.region).collect();
        let knee = law.velocityknee.unwrap_or_default();
        let knee = laws::knee(knee.low, knee.high, law.softlev);
        let spans = laws::spans(&kept_regions, knee);
        let ranges = laws::velocity_ranges(&spans, law.curve.as_deref());
        let levels: Vec<f64> = kept
            .iter()
            .map(|l| l.takes.first().map_or(0.0, |t| f64::from(t.intensity)))
            .collect();
        let pick = laws::Pick::read(&law.cycle, law.random, law.alternate);
        let gain = law.velvol.is_some_and(|v| v != 0.0).then(|| laws::VelGain {
            cutoff: law.velocitycutoff,
            soft: law.velvolsoft.unwrap_or(true),
            normalized: law.normalized,
            knee_width: f64::from(knee.1) - f64::from(knee.0) + 1.0,
            k: if kept_regions.contains(&laws::Region::Main) {
                laws::SOFT_K
            } else {
                4.0
            },
        });
        let mics = src.takes_of(&hit);
        let name = if pad.name == sound.name {
            pad.name.clone()
        } else {
            format!("{}→{}", pad.name, sound.name)
        };
        let usage = self.usage(pad, sound);
        let voice_group = self.chokes.of_pad.get(&sound.name).copied();
        let release_group =
            matches!(fade(law), Fade::NoteOff(_) | Fade::Aftertouch(_)).then(|| {
                let next = u32::try_from(self.release_groups.len()).unwrap_or(u32::MAX);
                *self
                    .release_groups
                    .entry(sound.name.clone())
                    .or_insert(next)
            });
        let counts: Vec<usize> = kept.iter().map(|l| l.takes.len()).collect();
        let borrows = laws::borrow_from(
            &kept_regions,
            &counts,
            pick,
            law.semimax,
            law.nohardsemi == Some(true),
        );
        self.report_laws(sound, pick, borrows.iter().any(|b| !b.is_empty()));
        let shape = Shape {
            gain,
            spans: &spans,
            levels: &levels,
            curve: law.curve.as_deref(),
        };
        for mt in &mics {
            let Some(&bus) = self.bus_of.get(mt.mic) else {
                continue;
            };
            if !usage.contains(mt.mic) {
                continue;
            }
            let Some(mic) = self.mic_level(sound, mt.mic) else {
                continue;
            };
            for (li, layer) in kept.iter().enumerate() {
                let Some(velocities) = ranges.get(li).cloned().flatten() else {
                    continue;
                };
                let borrowed = borrows.get(li).map_or(&[][..], Vec::as_slice);
                let own = if pick.cycle { layer.takes.len() } else { 1 };
                let mut lead: Vec<ir::StartRule> = extra.iter().cloned().collect();
                if pick.cycle {
                    lead.push(ir::StartRule::Cycle {
                        random: pick.random,
                    });
                }
                let letter = char::from(layer.letter);
                let label = format!("{name} {} {letter}", mt.mic);
                let mut own_group = self.group(
                    &label,
                    law,
                    bus,
                    &mic,
                    voice_group,
                    release_group,
                    Vec::new(),
                );
                shape.apply(&mut own_group, li, &velocities);
                self.zones(&mut own_group, mt, layer, &velocities, (keys, &hit), pick);
                if own_group.zones.is_empty() {
                    continue;
                }
                self.apply_positive_xtrafade(&mut own_group, law, mic.xtrafade);
                let mut candidates = vec![(laws::BorrowPick::Own, own_group)];
                // A fast repeat drawing a neighbour plays that layer's takes
                // at this layer's velocities, at the level the played velocity
                // gives the neighbour (B11).
                for &nb in borrowed {
                    let Some(other) = kept.get(nb) else {
                        continue;
                    };
                    let kind = if nb < li {
                        laws::BorrowPick::Lower
                    } else {
                        laws::BorrowPick::Upper
                    };
                    let label = format!("{label}<{}", char::from(other.letter));
                    let mut group = self.group(
                        &label,
                        law,
                        bus,
                        &mic,
                        voice_group,
                        release_group,
                        Vec::new(),
                    );
                    shape.apply(&mut group, nb, &velocities);
                    self.zones(&mut group, mt, other, &velocities, (keys, &hit), pick);
                    if !group.zones.is_empty() {
                        self.apply_positive_xtrafade(&mut group, law, mic.xtrafade);
                        candidates.push((kind, group));
                    }
                }
                if candidates.len() == 1 {
                    let (_, mut own_group) = candidates.remove(0);
                    own_group.start = and_all(&lead, None);
                    self.inst.groups.push(own_group);
                    continue;
                }
                let has_lower = candidates
                    .iter()
                    .any(|(p, _)| *p == laws::BorrowPick::Lower);
                let has_upper = candidates
                    .iter()
                    .any(|(p, _)| *p == laws::BorrowPick::Upper);
                let seed = law.randomseed.unwrap_or(laws::DEFAULT_SEED);
                let seq = laws::borrow_sequence(
                    own,
                    has_lower,
                    has_upper,
                    seed,
                    usize::from(laws::BORROW_STEPS),
                );
                candidates.retain(|(p, _)| *p == laws::BorrowPick::Own || seq.contains(p));
                let base = self.inst.groups.len();
                let all_indices: Vec<usize> = (base..base + candidates.len()).collect();
                let length = u8::try_from(seq.len()).unwrap_or(u8::MAX);
                for (kind, mut group) in candidates {
                    if kind == laws::BorrowPick::Own {
                        group.start = and_all(&lead, None);
                        for &g in &all_indices {
                            group.start.push((
                                ir::Join::AndNot,
                                ir::StartRule::Recent {
                                    group: g,
                                    ms: laws::BORROW_MS,
                                },
                            ));
                        }
                    }
                    for (s, &picked) in seq.iter().enumerate() {
                        if picked != kind {
                            continue;
                        }
                        let position = u8::try_from((s + 1) % seq.len()).unwrap_or(0);
                        let rr = ir::StartRule::RoundRobin {
                            scope: ir::RrScope::Key,
                            position,
                            length,
                            random: false,
                            no_repeat: false,
                            release_redraws: false,
                        };
                        for &g in &all_indices {
                            append_term(
                                &mut group.start,
                                &lead,
                                [
                                    ir::StartRule::Recent {
                                        group: g,
                                        ms: laws::BORROW_MS,
                                    },
                                    rr.clone(),
                                ],
                            );
                        }
                    }
                    self.inst.groups.push(group);
                }
            }
        }
    }

    /// `layer`'s takes in mic `mt` as zones of `group` on `keys`, answering
    /// `velocities`: one cycle slot per take, or its first take alone
    /// without `H`.
    fn zones(
        &mut self,
        group: &mut ir::Group,
        mt: &MicTakes<'_>,
        layer: &Layer<'_>,
        velocities: &RangeInclusive<u8>,
        (keys, hit): (&[u8], &str),
        pick: laws::Pick,
    ) {
        let slots = if pick.cycle { layer.takes.len() } else { 1 };
        for (slot, stat) in layer.takes.iter().take(slots).enumerate() {
            let Some(take) = mt
                .takes
                .iter()
                .find(|t| t.layer == layer.letter && t.rr == stat.rr)
            else {
                continue;
            };
            let Some(sample) = self.sample(mt, take, hit) else {
                continue;
            };
            let frames = self.inst.samples.get(sample).map_or(0, |s| s.frames);
            for run in laws::key_runs(keys) {
                group.zones.push(ir::Zone {
                    id: self.next_zone,
                    sample,
                    keys: run.clone(),
                    velocities: velocities.clone(),
                    velocity_fade: (0, 0),
                    key_fade: (0, 0),
                    crossfades: Vec::new(),
                    root: *run.start(),
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 0,
                    end: frames,
                    start_mod: 0,
                    loops: Vec::new(),
                    reverse: false,
                    mix: Vec::new(),
                    slot: u16::try_from(slot).unwrap_or(u16::MAX),
                    envelopes: Vec::new(),
                });
                self.next_zone += 1;
            }
        }
    }

    /// The bank mics `pad` sounds in: the preset's usage for its position,
    /// else its `usemic` and its position's close mics. A stereo pair counts
    /// when either side is named.
    fn usage(&self, pad: &KitPad, sound: &KitPad) -> BTreeSet<String> {
        let position = self.kit.positions.get(sound.position);
        let usage = position.and_then(|p| p.usage.clone()).unwrap_or_else(|| {
            let mut mics: Vec<String> = sound.laws.usemic.clone().unwrap_or_default();
            mics.extend(position.map(|p| p.close.clone()).unwrap_or_default());
            mics.extend(sound.laws.closemic.clone().unwrap_or_default());
            mics.extend(pad.laws.usemic.clone().unwrap_or_default());
            Usage {
                all_but: false,
                mics,
            }
        });
        self.mics
            .iter()
            .filter(|m| usage.uses_any(&[m.as_str(), &format!("{m}R")]))
            .cloned()
            .collect()
    }

    /// How `pad` sounds in `mic` (B13); `None` when it starts no voice
    /// there: a muted mic, or bleed (a mic that is not the pad's own) on a
    /// channel whose bleed is off (`nobleed`, `leakvol 0`).
    fn mic_level(&self, pad: &KitPad, mic: &str) -> Option<MicLevel> {
        let position = self.kit.positions.get(pad.position)?;
        let names = |l: &Option<Vec<String>>| {
            l.as_ref().is_some_and(|l| {
                l.iter()
                    .any(|m| m == mic || m.strip_suffix('R') == Some(mic))
            })
        };
        if names(&pad.laws.mutemic) {
            return None;
        }
        let close = position.close.iter().any(|c| c == mic) || names(&pad.laws.closemic);
        let mut level = pad.laws.pvolume.unwrap_or(1.0);
        if let Some((_, l)) = pad.laws.leakvolume.iter().find(|(m, _)| m == mic) {
            level *= l;
        }
        let ch = self.channel(mic);
        if !close {
            let ch = ch.as_ref()?;
            let bleed = if ch.nobleed { 0.0 } else { ch.leakvol };
            if bleed <= 0.0 {
                return None;
            }
            level *= bleed;
        }
        let ambient = self.kit.mics.iter().any(|m| m.name == mic && m.ambient);
        let xtrafade = ch.map_or(0.0, |c| c.xtrafade);
        Some(MicLevel {
            gain: level,
            invert: names(&pad.laws.phasemic),
            ambient: ambient && !close,
            xtrafade,
        })
    }

    /// Positive `xtrafade` starts a linear fade to silence at hit start over
    /// `xtrafade` times the pitched sample length (B14) `[ref]`. When a start
    /// fade is already set, the shorter fade wins.
    fn apply_positive_xtrafade(&self, group: &mut ir::Group, laws: &PadLaws, xtrafade: f64) {
        if xtrafade <= 0.0 {
            return;
        }
        let Some(sample) = group
            .zones
            .first()
            .and_then(|z| self.inst.samples.get(z.sample))
        else {
            return;
        };
        let Some(cut) = laws::xtrafade_seconds(sample.frames, sample.rate, laws.pitch, xtrafade)
        else {
            return;
        };
        let cut = cut as f32;
        if group.envelope.one_shot && group.envelope.sustain == 0.0 {
            group.envelope.decay = group.envelope.decay.min(cut);
        } else {
            group.envelope.decay = cut;
            group.envelope.decay_shape = 0.0;
            group.envelope.sustain = 0.0;
            if matches!(fade(laws), Fade::None) {
                group.envelope.one_shot = true;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn group(
        &self,
        name: &str,
        laws: &PadLaws,
        bus: usize,
        mic: &MicLevel,
        voice_group: Option<usize>,
        release_group: Option<u32>,
        start: Vec<(ir::Join, ir::StartRule)>,
    ) -> ir::Group {
        let mut envelope = ir::Envelope::GATE;
        let (mut one_shot, mut pressure_stop) = (true, None);
        match fade(laws) {
            Fade::None => {}
            // The same linear fade, on a note-off or past the grab pressure.
            Fade::NoteOff(t) | Fade::Aftertouch(t) => {
                envelope.release = laws::fade_seconds(
                    t,
                    laws.faderelaxtime,
                    laws.fadexambient,
                    mic.ambient,
                    mic.xtrafade,
                ) as f32;
                envelope.release_shape = 0.0;
                if matches!(fade(laws), Fade::Aftertouch(_)) {
                    pressure_stop = Some(GRAB_PRESSURE);
                } else {
                    one_shot = false;
                }
            }
            Fade::AtStart(t) => {
                envelope.decay = laws::fade_seconds(
                    t,
                    laws.faderelaxtime,
                    laws.fadexambient,
                    mic.ambient,
                    mic.xtrafade,
                ) as f32;
                envelope.decay_shape = 0.0;
                envelope.sustain = 0.0;
                envelope.one_shot = true;
            }
        }
        let mut inserts = Vec::new();
        if mic.invert {
            inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Invert {
                    phase: true,
                    swap: false,
                },
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
        }
        ir::Group {
            name: name.to_owned(),
            volume_db: laws::db(mic.gain),
            tune: laws
                .pitch
                .filter(|p| *p > 0.0)
                .map_or(0.0, |p| 12.0 * p.log2()),
            keytrack: 0.0,
            envelope,
            one_shot,
            pressure_stop,
            release_group,
            start,
            polyphony: laws.maxpoly.filter(|p| *p > 0),
            bus,
            voice_group,
            inserts,
            ..ir::Group::DEFAULT
        }
    }

    fn sample(&mut self, mt: &MicTakes<'_>, take: &Take, hit: &str) -> Option<usize> {
        if let Some(&i) = self.samples.get(&(mt.bank, take.offset)) {
            return Some(i);
        }
        let (path, _) = self.sound.banks.get(mt.bank)?;
        let head = match (self.head)(mt.bank, take) {
            Ok(h) => h,
            Err(e) => {
                self.notes.add(
                    ir::Impact::Broken,
                    "take unreadable",
                    format!("{} @{}: {e}", path.display(), take.offset),
                );
                return None;
            }
        };
        let i = self.inst.samples.len();
        self.inst.samples.push(ir::Sample {
            name: format!("{hit}_{}{} {}", char::from(take.layer), take.rr, mt.mic),
            file: path.clone(),
            offset: take.offset,
            len: Some(head.riff),
            channels: head.channels,
            frames: head.frames,
            rate: head.rate,
            keystream: None,
            raw: None,
        });
        self.samples.insert((mt.bank, take.offset), i);
        Some(i)
    }

    fn report_laws(&mut self, pad: &KitPad, pick: laws::Pick, borrows: bool) {
        for n in &pad.laws.uncarried {
            self.notes.ignored(&format!("pad.{}", n.key()), &pad.name);
        }
        if !borrows && pick.borrow {
            self.notes.add(
                ir::Impact::Latent,
                "pad layer borrowing inactive",
                format!(
                    "{}: too few main layers or too many takes (semimax)",
                    pad.name
                ),
            );
        }
    }

    /// Controller distributions (B15) `[ref]`: `group DISTRIBUTION <d>` with
    /// `<d>Trig` (the pads that trigger it) and `<d>Ctrl` (a `MAP` of strictly
    /// decreasing thresholds on a controller pad). Higher CC selects earlier
    /// members (more closed): member `i` plays on `[map_i, map_{i-1} - 1]`,
    /// with `map_{-1} = 128` and the last member reaching down to `0`.
    fn distributions(&mut self) {
        let kit = self.kit;
        let groups = &kit.groups;
        let pads: BTreeSet<String> = kit.pads.iter().map(|p| p.name.clone()).collect();
        for d in groups
            .iter()
            .filter(|g| g.kind.as_deref() == Some("DISTRIBUTION"))
        {
            let trig = groups.iter().find(|g| g.name == format!("{}Trig", d.name));
            let ctrl = groups.iter().find(|g| g.name == format!("{}Ctrl", d.name));
            let (Some(trig), Some(ctrl)) = (trig, ctrl) else {
                continue;
            };
            let map = ctrl.members.iter().find_map(|m| {
                groups
                    .iter()
                    .find(|g| g.name == *m && g.kind.as_deref() == Some("MAP"))
            });
            let Some(map) = map else {
                continue;
            };
            let ctrl_pads: Vec<String> = map
                .members
                .iter()
                .flat_map(|m| chokes::resolve(m, groups, &pads))
                .collect();
            let driven = kit
                .pads
                .iter()
                .filter(|p| ctrl_pads.contains(&p.name))
                .any(|p| {
                    p.internal
                        .iter()
                        .any(|n| kit.controlled.iter().any(|(k, _)| k == n))
                });
            if !driven {
                self.notes.add(
                    ir::Impact::Latent,
                    "controller distribution without a controller",
                    &d.name,
                );
                continue;
            }
            if d.members.len() != map.maps.len() + 1 {
                self.notes.add(
                    ir::Impact::Audible,
                    "controller distribution shape",
                    format!(
                        "{}: {} members, {} thresholds",
                        d.name,
                        d.members.len(),
                        map.maps.len()
                    ),
                );
                continue;
            }
            let trig_pads: Vec<&KitPad> = trig
                .members
                .iter()
                .flat_map(|m| chokes::resolve(m, groups, &pads))
                .filter_map(|n| kit.pads.iter().find(|p| p.name == n))
                .collect();
            let ranges = laws::map_ranges(&map.maps);
            for (member, range) in d.members.iter().zip(ranges) {
                let Some(target) = chokes::resolve(member, groups, &pads)
                    .first()
                    .and_then(|n| kit.pads.iter().find(|p| p.name == *n))
                else {
                    continue;
                };
                for t in &trig_pads {
                    self.pad(
                        t,
                        target,
                        &t.notes,
                        Some(ir::StartRule::Controller {
                            cc: HAT_CC,
                            range: range.clone(),
                        }),
                    );
                }
            }
        }
    }
}

/// The stats layers of `pad`'s hit, following `substitute` when its
/// drum has none.
fn layers_of<'s>(
    sound: &'s Sound,
    kit: &'s Kit,
    notes: &mut Notes,
    pad: &'s KitPad,
) -> Option<(String, Vec<&'s StatLayer>)> {
    let mut seen = vec![pad.name.clone()];
    let mut at = pad;
    for _ in 0..8 {
        if let Some(hit) = &at.hit {
            let layers: Vec<&StatLayer> = sound
                .stats
                .layers_of(hit)
                .filter(|l| !l.takes.is_empty())
                .collect();
            if !layers.is_empty() {
                if at.name != pad.name {
                    notes.add(
                        ir::Impact::Audible,
                        "pad played by its substitute",
                        format!("{} → {}", pad.name, at.name),
                    );
                }
                return Some((hit.clone(), layers));
            }
        }
        let next = at.laws.substitute.as_ref().and_then(|s| {
            kit.pads
                .iter()
                .find(|p| p.name == *s && p.position == pad.position && !seen.contains(s))
        })?;
        seen.push(next.name.clone());
        at = next;
    }
    None
}

/// A kept layer of a hit: its letter, region and takes (lowest numbers first).
struct Layer<'s> {
    letter: u8,
    region: laws::Region,
    takes: Vec<&'s StatTake>,
}

/// How a pad sounds in one mic (B13).
struct MicLevel {
    /// Linear.
    gain: f64,
    /// `phasemic`: polarity flipped.
    invert: bool,
    /// An ambience mic the pad is not close in: fades run `fadexambient` longer.
    ambient: bool,
    /// Channel `xtrafade`: negative extends fades by `-xtrafade` s; positive
    /// cuts every hit from start to silence over `xtrafade` of its length (B14).
    xtrafade: f64,
}

/// Polyphonic aftertouch strictly above this (`65..=127`) ends a
/// `blocknoteoff 1` pad's hits (B14, the cymbal grab) `[ref]`.
pub const GRAB_PRESSURE: u8 = 64;

/// `lead` joined by `and`, then `last` (each rule once, in order).
fn and_all(lead: &[ir::StartRule], last: Option<ir::StartRule>) -> Vec<(ir::Join, ir::StartRule)> {
    lead.iter()
        .cloned()
        .chain(last)
        .map(|r| (ir::Join::And, r))
        .collect()
}

/// Appends one conjunction (`lead` and `tail`) to `start`, joining the term
/// with `Or` when `start` already holds earlier terms.
fn append_term(
    start: &mut Vec<(ir::Join, ir::StartRule)>,
    lead: &[ir::StartRule],
    tail: impl IntoIterator<Item = ir::StartRule>,
) {
    let mut first = !start.is_empty();
    for rule in lead.iter().cloned().chain(tail) {
        let join = if first {
            first = false;
            ir::Join::Or
        } else {
            ir::Join::And
        };
        start.push((join, rule));
    }
}

/// Shapes a group's level by velocity (`velvol`, B11).
struct Shape<'s> {
    gain: Option<laws::VelGain>,
    spans: &'s [laws::Span],
    levels: &'s [f64],
    curve: Option<&'s [(f64, f64)]>,
}

impl Shape<'_> {
    /// Gives `group` the level layer `li` plays at, over `velocities`.
    fn apply(&self, group: &mut ir::Group, li: usize, velocities: &RangeInclusive<u8>) {
        let Some(g) = self.gain else {
            return;
        };
        let table: Vec<f64> = (0..=127u8)
            .map(|v| {
                let v = v.clamp(*velocities.start(), *velocities.end());
                laws::velocity_gain(laws::shaped(v, self.curve), li, self.spans, self.levels, g)
            })
            .collect();
        let top = table.iter().copied().fold(0.0f64, f64::max);
        if top <= 0.0 {
            return;
        }
        group.volume_db += laws::db(top);
        group.shapers.push(ir::Transfer {
            source: ir::Source::Velocity,
            table: table.iter().map(|g| (g / top) as f32).collect(),
            smooth_s: 0.0,
            stepped: false,
        });
        group.mods.push(ir::Mod {
            name: "velvol".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        });
    }
}

/// What ends a pad's hits early (B14).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fade {
    /// They ring out.
    None,
    /// A note-off fades them to silence over this many seconds.
    NoteOff(f64),
    /// Polyphonic aftertouch does (the cymbal grab).
    Aftertouch(f64),
    /// Each is cut to this length from its start (`fadestart 1`).
    AtStart(f64),
}

/// A pad's fade: `fade 1` and a `fadetime` above 0 (reading: `fade`
/// defaults off); then `fadestart 1` cuts at the start, otherwise the
/// event is aftertouch with `blocknoteoff 1` and the note-off without.
fn fade(laws: &PadLaws) -> Fade {
    let t = laws.fadetime.unwrap_or(0.0);
    if laws.fade.is_none_or(|f| f == 0.0) || t <= 0.0 {
        return Fade::None;
    }
    if laws.fadestart.is_some_and(|f| f != 0.0) {
        Fade::AtStart(t)
    } else if laws.blocknoteoff == Some(true) {
        Fade::Aftertouch(t)
    } else {
        Fade::NoteOff(t)
    }
}

/// Bus volume standing for a mute where a fader has no mute of its own.
const SILENT_DB: f32 = -144.0;

/// Whether a send carries signal.
fn plays(s: &Send) -> bool {
    s.active && !s.blocked
}

/// The bus pairs a channel's route and first-bank sends name.
fn targets(ch: &Channel) -> Vec<u32> {
    let mut out: Vec<u32> = ch.route.and_then(Route::buss).into_iter().collect();
    out.extend(
        ch.sends
            .iter()
            .filter(|s| plays(s) && !s.second)
            .map(|s| s.pair),
    );
    out
}

/// Whether `ch`'s bleed sends (the second bank) feed each pair as its own
/// sends do: the bus carries a channel's bleed with its own takes, so only
/// then do the bus's sends carry both right.
fn bleed_sends_match(ch: &Channel) -> bool {
    let bank = |second: bool| -> BTreeMap<u32, (u64, bool)> {
        ch.sends
            .iter()
            .filter(|s| plays(s) && s.second == second)
            .map(|s| (s.pair, (s.volume.to_bits(), s.pre_fader)))
            .collect()
    };
    bank(false) == bank(true)
}

/// SD bus pairs in an order where every pair comes before each pair it
/// routes or sends to, from `roots` and what `next` says each pair feeds.
struct FeedOrder {
    pairs: Vec<u32>,
    /// Pairs whose feed closes a loop; that feed is left out.
    loops: Vec<u32>,
}

fn feed_order(roots: &BTreeSet<u32>, next: impl Fn(u32) -> Vec<u32>) -> FeedOrder {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Open,
        Done,
    }
    fn visit(
        p: u32,
        next: &dyn Fn(u32) -> Vec<u32>,
        marks: &mut BTreeMap<u32, Mark>,
        out: &mut FeedOrder,
    ) {
        match marks.get(&p) {
            Some(Mark::Done) => return,
            Some(Mark::Open) => {
                out.loops.push(p);
                return;
            }
            None => {}
        }
        marks.insert(p, Mark::Open);
        for q in next(p) {
            visit(q, next, marks, out);
        }
        marks.insert(p, Mark::Done);
        out.pairs.push(p);
    }
    let mut out = FeedOrder {
        pairs: Vec::new(),
        loops: Vec::new(),
    };
    let mut marks = BTreeMap::new();
    for &p in roots {
        visit(p, &next, &mut marks, &mut out);
    }
    // Post-order lists a pair after the pairs it feeds.
    out.pairs.reverse();
    out
}
