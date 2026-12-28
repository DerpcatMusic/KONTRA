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
use crate::config::{Channel, PadLaws, Route, Send, SendTap, Usage};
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

/// The velocities one kept take plays (`None`: none).
type TakeRange = Option<RangeInclusive<u8>>;

/// Default voice-steal fade time in seconds when `polytime` is unset or `<= 0`
/// (`[ref]`: `0 -> 0.0002` s).
const DEFAULT_POLYTIME_S: f64 = 0.0002;

/// Where a bank mic's voices route.
#[derive(Clone, Copy, Debug)]
enum MicBus {
    /// Single bus (mono mic or collapsed stereo pair), with an optional shadow
    /// bleed bus when second-bank sends differ from first-bank sends.
    Single { close: usize, bleed: Option<usize> },
    /// Dual mono buses when a stereo pair's right half has independent FX,
    /// route, or sends.
    Dual {
        left_close: usize,
        left_bleed: Option<usize>,
        right_close: usize,
        right_bleed: Option<usize>,
    },
}

type MicTarget = (usize, &'static str, Option<[[f32; 2]; 2]>);

impl MicBus {
    fn remap(&mut self, map: &[usize]) {
        let m = |i: &mut usize| {
            if let Some(&new) = map.get(*i) {
                *i = new;
            }
        };
        let m_opt = |opt: &mut Option<usize>| {
            if let Some(i) = opt {
                m(i);
            }
        };
        match self {
            Self::Single { close, bleed } => {
                m(close);
                m_opt(bleed);
            }
            Self::Dual {
                left_close,
                left_bleed,
                right_close,
                right_bleed,
            } => {
                m(left_close);
                m_opt(left_bleed);
                m(right_close);
                m_opt(right_bleed);
            }
        }
    }

    fn targets(self, close_voice: bool) -> [Option<MicTarget>; 2] {
        match self {
            Self::Single { close, bleed } => {
                let bus = if close_voice {
                    close
                } else {
                    bleed.unwrap_or(close)
                };
                [Some((bus, "", None)), None]
            }
            Self::Dual {
                left_close,
                left_bleed,
                right_close,
                right_bleed,
            } => {
                let bl = if close_voice {
                    left_close
                } else {
                    left_bleed.unwrap_or(left_close)
                };
                let br = if close_voice {
                    right_close
                } else {
                    right_bleed.unwrap_or(right_close)
                };
                [
                    Some((bl, "", Some([[1.0, 0.0], [1.0, 0.0]]))),
                    Some((br, "R", Some([[0.0, 1.0], [0.0, 1.0]]))),
                ]
            }
        }
    }
}

struct Builder<'a, 'h> {
    kit: &'a Kit,
    sound: &'a Sound,
    head: &'h mut HeadReader<'h>,
    notes: &'h mut Notes,
    inst: ir::Instrument,
    mics: Vec<String>,
    samples: BTreeMap<(usize, u64), usize>,
    bus_of: BTreeMap<String, MicBus>,
    chokes: chokes::Chokes,
    pad_voice_groups: BTreeMap<String, usize>,
    release_groups: BTreeMap<String, u32>,
    pending_sidechains: Vec<(usize, usize, String, String)>,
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
    let chokes = chokes::build(&kit.groups, &pads);
    let pad_voice_groups = chokes.of_pad.clone();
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
        chokes,
        pad_voice_groups,
        release_groups: BTreeMap::new(),
        pending_sidechains: Vec::new(),
        next_zone: 0,
    };
    b.report_kit();
    b.mics = b.mic_names();
    b.buses();
    b.inst.voice_groups.clone_from(&b.chokes.voice_groups);
    let sounding = || {
        kit.pads.iter().filter(|pad| {
            pad.hit.is_some() && pad.laws.nosound != Some(true) && pad.laws.dummy != Some(true)
        })
    };
    for pad in sounding().filter(|p| !p.notes.is_empty()) {
        b.pad(pad, pad, &pad.notes, None);
    }
    let routed = b.distributions();
    for pad in sounding().filter(|p| p.notes.is_empty()) {
        if routed.contains(&(pad.position, pad.name.as_str())) {
            continue;
        }
        let (impact, reason) =
            if pad.laws.soundsource.is_some() && b.relay_target_key(&pad.name).is_some() {
                (ir::Impact::Cosmetic, "indirect relay pad")
            } else if pad.internal.is_empty() {
                (ir::Impact::Cosmetic, "kit pad without a MIDI alias")
            } else if pad.internal.iter().all(|&n| n < 128) {
                (ir::Impact::Cosmetic, "pad unmapped by preset MIDI routing")
            } else {
                (ir::Impact::Latent, "unresolved virtual pad")
            };
        b.notes.add(impact, reason, &pad.name);
    }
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
            soloout: false,
            nobleed: mic.nobleed,
            leakvol: 1.0,
            xtrafade: 0.0,
            route: None,
            track: None,
            sidechain: None,
            effects: Vec::new(),
            sends: Vec::new(),
            other: Vec::new(),
        })
    }

    fn buses(&mut self) {
        let defined_pairs: BTreeSet<u32> = self
            .kit
            .mixer
            .busses
            .iter()
            .filter_map(|(i, _)| (*i % 2 == 0).then_some(*i / 2))
            .collect();
        // (bus_index, channel, second_bank_sends, is_stereo_pair)
        let mut feeds: Vec<(usize, Channel, bool, bool)> = Vec::new();
        for name in self.mics.clone() {
            let left = self.channel(&name);
            let right = self.channel(&format!("{name}R"));
            if let (Some(l), Some(r)) = (&left, &right)
                && right_differs(l, r)
            {
                let left_close = self.inst.buses.len();
                let mut bus_l = ir::Bus::new(name.clone());
                self.strip(&mut bus_l, l, None, Some(left_close));
                self.inst.buses.push(bus_l);
                feeds.push((left_close, l.clone(), false, false));

                let left_bleed = if !bleed_sends_match(l, &defined_pairs) {
                    let idx = self.inst.buses.len();
                    let mut b = ir::Bus::new(format!("{name} (Bleed)"));
                    self.strip(&mut b, l, None, Some(idx));
                    self.inst.buses.push(b);
                    feeds.push((idx, l.clone(), true, false));
                    Some(idx)
                } else {
                    None
                };

                let right_name = format!("{name}R");
                let right_close = self.inst.buses.len();
                let mut bus_r = ir::Bus::new(right_name.clone());
                self.strip(&mut bus_r, r, None, Some(right_close));
                self.inst.buses.push(bus_r);
                feeds.push((right_close, r.clone(), false, false));

                let right_bleed = if !bleed_sends_match(r, &defined_pairs) {
                    let idx = self.inst.buses.len();
                    let mut b = ir::Bus::new(format!("{right_name} (Bleed)"));
                    self.strip(&mut b, r, None, Some(idx));
                    self.inst.buses.push(b);
                    feeds.push((idx, r.clone(), true, false));
                    Some(idx)
                } else {
                    None
                };

                self.bus_of.insert(
                    name,
                    MicBus::Dual {
                        left_close,
                        left_bleed,
                        right_close,
                        right_bleed,
                    },
                );
            } else {
                let close = self.inst.buses.len();
                let mut bus = ir::Bus::new(name.clone());
                let is_stereo = right.is_some();
                let bleed = if let Some(l) = &left {
                    self.strip(&mut bus, l, right.as_ref(), Some(close));
                    feeds.push((close, l.clone(), false, is_stereo));
                    self.inst.buses.push(bus);
                    if !bleed_sends_match(l, &defined_pairs) {
                        let idx = self.inst.buses.len();
                        let mut b = ir::Bus::new(format!("{name} (Bleed)"));
                        self.strip(&mut b, l, right.as_ref(), Some(idx));
                        self.inst.buses.push(b);
                        feeds.push((idx, l.clone(), true, is_stereo));
                        Some(idx)
                    } else {
                        None
                    }
                } else {
                    self.inst.buses.push(bus);
                    None
                };
                self.bus_of.insert(name, MicBus::Single { close, bleed });
            }
        }
        self.sd_busses(&feeds);
        self.reorder_buses_for_sidechains();
        self.resolve_sidechains();
    }

    /// Resolves a Toontrack sidechain target name (`"Oh"`, `"Bus 16"`,
    /// `"Bus 15/16"`) to an index in `self.inst.buses`.
    fn resolve_sidechain_bus_index(&self, sc_name: &str) -> Option<usize> {
        let trimmed = sc_name.trim();
        if let Some(idx) = self
            .inst
            .buses
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(trimmed))
        {
            return Some(idx);
        }
        if let Some(pair) = parse_bus_pair_name(trimmed) {
            let canonical = format!("Bus {}", pair + 1);
            return self
                .inst
                .buses
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(&canonical));
        }
        None
    }

    /// Topologically reorders `self.inst.buses` when pending external sidechains
    /// exist so every audio send (`from < to`) and every external sidechain
    /// (`src < dst`) points strictly forward/backward as required by the engine's
    /// bus pass (`earlier_buses`). Uses a min-index Kahn queue so unconstrained
    /// relative bus order stays identical.
    fn reorder_buses_for_sidechains(&mut self) {
        if self.pending_sidechains.is_empty() {
            return;
        }
        let n = self.inst.buses.len();
        if n <= 1 {
            return;
        }
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut indeg: Vec<usize> = vec![0; n];
        let mut edges: BTreeSet<(usize, usize)> = BTreeSet::new();

        for (u, bus) in self.inst.buses.iter().enumerate() {
            for s in &bus.sends {
                if s.bus < n && s.bus != u && edges.insert((u, s.bus)) {
                    if let Some(list) = adj.get_mut(u) {
                        list.push(s.bus);
                    }
                    if let Some(deg) = indeg.get_mut(s.bus) {
                        *deg += 1;
                    }
                }
            }
        }
        for (dst, _, _, sc_name) in &self.pending_sidechains {
            if let Some(src) = self.resolve_sidechain_bus_index(sc_name)
                && src < n
                && *dst < n
                && src != *dst
                && edges.insert((src, *dst))
            {
                if let Some(list) = adj.get_mut(src) {
                    list.push(*dst);
                }
                if let Some(deg) = indeg.get_mut(*dst) {
                    *deg += 1;
                }
            }
        }

        let mut ready: BTreeSet<usize> = indeg
            .iter()
            .enumerate()
            .filter_map(|(i, &d)| (d == 0).then_some(i))
            .collect();
        let mut order: Vec<usize> = Vec::with_capacity(n);
        while let Some(u) = ready.pop_first() {
            order.push(u);
            if let Some(neighbors) = adj.get(u) {
                for &v in neighbors {
                    if let Some(deg) = indeg.get_mut(v) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            ready.insert(v);
                        }
                    }
                }
            }
        }
        if order.len() != n {
            // Cyclic audio+sidechain graph: leave original bus order so
            // `resolve_sidechains` reports the uncarryable sidechain honestly.
            return;
        }
        if order.iter().enumerate().all(|(new, &old)| new == old) {
            return;
        }

        let mut old_to_new = vec![0usize; n];
        for (new, &old) in order.iter().enumerate() {
            if let Some(slot) = old_to_new.get_mut(old) {
                *slot = new;
            }
        }

        let mut old_buses: Vec<Option<ir::Bus>> = std::mem::take(&mut self.inst.buses)
            .into_iter()
            .map(Some)
            .collect();
        let mut new_buses: Vec<ir::Bus> = Vec::with_capacity(n);
        for old in order {
            if let Some(mut bus) = old_buses.get_mut(old).and_then(Option::take) {
                for s in &mut bus.sends {
                    if let Some(&mapped) = old_to_new.get(s.bus) {
                        s.bus = mapped;
                    }
                }
                new_buses.push(bus);
            }
        }
        self.inst.buses = new_buses;
        for mb in self.bus_of.values_mut() {
            mb.remap(&old_to_new);
        }
        for (dst, _, _, _) in &mut self.pending_sidechains {
            if let Some(&mapped) = old_to_new.get(*dst) {
                *dst = mapped;
            }
        }
    }

    fn resolve_sidechains(&mut self) {
        let pending = std::mem::take(&mut self.pending_sidechains);
        for (dst_bus, insert_idx, ch_name, sc_name) in pending {
            let src_bus = self.resolve_sidechain_bus_index(&sc_name);
            let resolved = src_bus.filter(|&src| src < dst_bus).and_then(|src| {
                let bus = self.inst.buses.get_mut(dst_bus)?;
                let fx = bus.inserts.get_mut(insert_idx)?.as_mut()?;
                let src_u16 = u16::try_from(src).ok()?;
                match &mut fx.kind {
                    ir::EffectKind::Gate(g) => {
                        g.sidechain_bus = Some(src_u16);
                        Some(())
                    }
                    ir::EffectKind::Compressor(c) => {
                        c.sidechain_bus = Some(src_u16);
                        Some(())
                    }
                    ir::EffectKind::MultibandComp(m) => {
                        m.sidechain_bus = Some(src_u16);
                        Some(())
                    }
                    ir::EffectKind::Transient(t) => {
                        t.sidechain_bus = Some(src_u16);
                        Some(())
                    }
                    _ => None,
                }
            });
            if resolved.is_none() {
                self.notes.add(
                    ir::Impact::Audible,
                    "mixer sidechain not carried",
                    format!("{ch_name} <- {sc_name}"),
                );
            }
        }
    }

    /// A channel's level, pan, effects and polarity on `bus`; `right` is
    /// the other half of a stereo pair. When `right` is present and the pair
    /// narrows/folds stereo width, has asymmetric L/R gains, or differs in
    /// mute/polarity, emits an exact 2×2 `ir::EffectKind::Matrix`.
    fn strip(
        &mut self,
        bus: &mut ir::Bus,
        l: &Channel,
        right: Option<&Channel>,
        bus_idx: Option<usize>,
    ) {
        if let Some(r) = right {
            bus.muted = l.mute && r.mute;
            bus.solo = l.solo || r.solo;
            bus.solo_safe = l.soloout || r.soloout;
            let (gl_mag, gr_mag) = if bus.muted {
                (l.volume, r.volume)
            } else {
                (
                    if l.mute { 0.0 } else { l.volume },
                    if r.mute { 0.0 } else { r.volume },
                )
            };
            let gl = gl_mag * if l.phasereverse { -1.0 } else { 1.0 };
            let gr = gr_mag * if r.phasereverse { -1.0 } else { 1.0 };
            let v_bus = gl.abs().max(gr.abs());
            bus.volume_db = laws::db(v_bus);
            bus.pan = 0.0;
            self.push_effects(bus, l, bus_idx);
            if v_bus > 0.0 {
                let sl = (gl / v_bus) as f32;
                let sr = (gr / v_bus) as f32;
                let pl = l.pan.clamp(0.0, 1.0) as f32;
                let pr = r.pan.clamp(0.0, 1.0) as f32;
                let m = [[sl * (1.0 - pl), sr * (1.0 - pr)], [sl * pl, sr * pr]];
                let approx = |a: [[f32; 2]; 2], b: [[f32; 2]; 2]| {
                    (a[0][0] - b[0][0]).abs() < 1e-5
                        && (a[0][1] - b[0][1]).abs() < 1e-5
                        && (a[1][0] - b[1][0]).abs() < 1e-5
                        && (a[1][1] - b[1][1]).abs() < 1e-5
                };
                if approx(m, [[1.0, 0.0], [0.0, 1.0]]) {
                    // Unity stereo pass-through: no utility insert needed.
                } else if approx(m, [[-1.0, 0.0], [0.0, -1.0]]) {
                    bus.inserts.push(Some(ir::Effect {
                        kind: ir::EffectKind::Invert {
                            phase: true,
                            swap: false,
                        },
                        bypass: false,
                        output: 1.0,
                        dry: 0.0,
                    }));
                } else {
                    bus.inserts.push(Some(ir::Effect {
                        kind: ir::EffectKind::Matrix(m),
                        bypass: false,
                        output: 1.0,
                        dry: 0.0,
                    }));
                }
            }
            if let Some(sc) = l.sidechain.as_deref().or(r.sidechain.as_deref()) {
                self.notes.add(
                    ir::Impact::Audible,
                    "mixer sidechain not carried",
                    format!("{} <- {sc}", l.name),
                );
            }
            for o in l.other.iter().chain(&r.other) {
                self.notes.add(
                    ir::Impact::Audible,
                    &format!("mixer {} not carried", o.key()),
                    &l.name,
                );
            }
        } else {
            bus.volume_db = laws::db(l.volume);
            bus.pan = (l.pan * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
            bus.muted = l.mute;
            bus.solo = l.solo;
            bus.solo_safe = l.soloout;
            self.push_effects(bus, l, bus_idx);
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
            if let Some(sc) = &l.sidechain {
                self.notes.add(
                    ir::Impact::Audible,
                    "mixer sidechain not carried",
                    format!("{} <- {sc}", l.name),
                );
            }
            for o in &l.other {
                self.notes.add(
                    ir::Impact::Audible,
                    &format!("mixer {} not carried", o.key()),
                    &l.name,
                );
            }
        }
    }

    fn push_effects(&mut self, bus: &mut ir::Bus, ch: &Channel, bus_idx: Option<usize>) {
        let mut sorted: Vec<&crate::config::EffectSlot> = ch.effects.iter().collect();
        sorted.sort_by_key(|s| s.slot);
        for slot in sorted {
            let chain = fx::effect_chain(slot);
            if chain.is_empty() {
                continue;
            }
            let target = usize::try_from(slot.slot).unwrap_or(usize::MAX).min(63);
            let start = bus.inserts.len().max(target);
            bus.inserts.resize(start, None);
            let mut carried_sc = false;
            for (effect, note) in chain {
                let placeholder = matches!(
                    effect.kind,
                    ir::EffectKind::Other | ir::EffectKind::OtherWet
                );
                let insert_idx = bus.inserts.len();
                let supports_sc = matches!(
                    effect.kind,
                    ir::EffectKind::Gate(_)
                        | ir::EffectKind::Compressor(_)
                        | ir::EffectKind::MultibandComp(_)
                        | ir::EffectKind::Transient(_)
                );
                bus.inserts.push(Some(effect));
                if supports_sc
                    && let Some(sc) = &slot.sidechain
                    && let Some(dst) = bus_idx
                {
                    self.pending_sidechains
                        .push((dst, insert_idx, ch.name.clone(), sc.clone()));
                    carried_sc = true;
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
                        format!("{}: {note}", ch.name),
                    );
                }
            }
            if !carried_sc && let Some(sc) = &slot.sidechain {
                self.notes.add(
                    ir::Impact::Audible,
                    "mixer sidechain not carried",
                    format!("{} slot {} <- {sc}", ch.name, slot.slot),
                );
            }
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
        self.strip(&mut bus, &left, half(1).as_ref(), None);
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
    fn sd_busses(&mut self, feeds: &[(usize, Channel, bool, bool)]) {
        let busses = &self.kit.mixer.busses;
        let half = |n: u32| busses.iter().find(|(i, _)| *i == n).map(|(_, c)| c.clone());
        let next = |p: u32| half(2 * p).map(|c| targets(&c, false)).unwrap_or_default();
        let mut roots: BTreeSet<u32> = feeds
            .iter()
            .flat_map(|(_, c, second, _)| targets(c, *second))
            .collect();
        // Ensure any SD bus pair named as a sidechain source is also materialized
        // when present in the preset.
        for sc_name in feeds
            .iter()
            .flat_map(|(_, c, _, _)| {
                c.sidechain
                    .iter()
                    .chain(c.effects.iter().filter_map(|e| e.sidechain.as_ref()))
            })
            .chain(busses.iter().flat_map(|(_, c)| {
                c.sidechain
                    .iter()
                    .chain(c.effects.iter().filter_map(|e| e.sidechain.as_ref()))
            }))
        {
            if let Some(pair) = parse_bus_pair_name(sc_name)
                && half(2 * pair).is_some()
            {
                roots.insert(pair);
            }
        }
        let order = feed_order(&roots, next);
        let mut made: BTreeMap<u32, usize> = BTreeMap::new();
        let mut pair_feeds: Vec<(usize, Channel, bool, bool)> = Vec::new();
        for &p in &order.pairs {
            let Some(left) = half(2 * p) else {
                self.notes.add(
                    ir::Impact::Audible,
                    "mixer route to a missing bus",
                    format!("bus {} is not in the preset", p + 1),
                );
                continue;
            };
            let right = half(2 * p + 1);
            if right.as_ref().is_some_and(|r| right_differs(&left, r)) {
                self.notes.add(
                    ir::Impact::Audible,
                    "stereo bus right-half independent FX/route/sends not carried",
                    format!("Bus {}", p + 1),
                );
            }
            let bus_idx = self.inst.buses.len();
            let mut bus = ir::Bus::new(format!("Bus {}", p + 1));
            self.strip(&mut bus, &left, right.as_ref(), Some(bus_idx));
            pair_feeds.push((bus_idx, left, false, right.is_some()));
            made.insert(p, bus_idx);
            self.inst.buses.push(bus);
        }
        for p in order.loops {
            self.notes.add(
                ir::Impact::Audible,
                "mixer bus loop",
                format!("bus {} feeds a bus that feeds it", p + 1),
            );
        }
        for (from, ch, second, is_stereo) in feeds.iter().chain(&pair_feeds) {
            self.route(*from, ch, *second, *is_stereo, &made);
        }
    }

    /// `ch`'s route and sends (from bank `second`: `false` close, `true` bleed)
    /// from bus `from` onto the pair buses `made`.
    fn route(
        &mut self,
        from: usize,
        ch: &Channel,
        second: bool,
        is_stereo: bool,
        made: &BTreeMap<u32, usize>,
    ) {
        let mut sends: Vec<ir::BusSend> = Vec::new();
        let mut to_main = true;
        let mut output = 0;
        match ch.effective_route() {
            Some(r) if r.buss().is_some() => {
                to_main = false;
                if let Some(&to) = r.buss().and_then(|n| made.get(&n)) {
                    sends.push(ir::BusSend {
                        bus: to,
                        level: 1.0,
                        post_fader: true,
                        ..ir::BusSend::DEFAULT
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
        for s in ch.sends.iter().filter(|s| plays(s) && s.second == second) {
            if let Some(&to) = made.get(&s.pair) {
                let (post_fader, pre_fx) = match s.tap {
                    SendTap::PostFader => (true, false),
                    SendTap::PostFxPreFader => (false, false),
                    SendTap::PreFx => (false, true),
                };
                // On a collapsed stereo pair, left sends with `pan 0` (matching
                // right's `pan 1`) are standard unity stereo sends (centered).
                let pan = if is_stereo && s.pan.abs() <= 1e-4 {
                    0.0
                } else {
                    (s.pan * 2.0 - 1.0).clamp(-1.0, 1.0) as f32
                };
                sends.push(ir::BusSend {
                    bus: to,
                    level: s.volume as f32,
                    post_fader,
                    pre_fx,
                    pan,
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
        let env = position.map_or(1.0, |p| p.adjust.env);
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
        let softlev = if law.softlevoff == Some(true) {
            None
        } else {
            law.softlev
        };
        let knee = laws::knee(knee.low, knee.high, softlev);
        let spans = laws::spans(&kept_regions, knee);
        let velvoldown = law.velvoldown == Some(true);
        let ranges = laws::velocity_ranges_with(&spans, law.curve.as_deref(), velvoldown);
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
        let voice_group = self.pad_voice_group(&sound.name, law);
        let release_group =
            matches!(fade(law), Fade::NoteOff(_) | Fade::Aftertouch(_)).then(|| {
                let next = u32::try_from(self.release_groups.len()).unwrap_or(u32::MAX);
                *self
                    .release_groups
                    .entry(sound.name.clone())
                    .or_insert(next)
            });
        let off_by = self
            .chokes
            .off_by
            .get(&sound.name)
            .cloned()
            .unwrap_or_default();
        let choke = (voice_group, off_by.as_slice());
        let counts: Vec<usize> = kept.iter().map(|l| l.takes.len()).collect();
        let splits = pick
            .splits()
            .then(|| laws::take_ranges(&kept_regions, knee, &counts, law.curve.as_deref()));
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
            let Some(&mic_bus) = self.bus_of.get(mt.mic) else {
                continue;
            };
            if !usage.contains(mt.mic) {
                continue;
            }
            let Some(mic) = self.mic_level(sound, mt.mic) else {
                continue;
            };
            let targets_for_mic = mic_bus.targets(mic.close);
            for (bus, suffix, extract) in targets_for_mic.into_iter().flatten() {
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
                    let label = format!("{name} {}{suffix} {letter}", mt.mic);
                    let mut own_group = self.group(
                        &label,
                        law,
                        bus,
                        &mic,
                        choke,
                        release_group,
                        extract,
                        Vec::new(),
                    );
                    shape.apply(&mut own_group, li, &velocities);
                    apply_autoattack(&mut own_group, law);
                    let split = splits.as_ref().and_then(|s| s.get(li)).map(Vec::as_slice);
                    self.zones(
                        &mut own_group,
                        mt,
                        layer,
                        law,
                        (&velocities, split),
                        (keys, &hit),
                        pick,
                    );
                    if own_group.zones.is_empty() {
                        continue;
                    }
                    self.apply_fade_ratio(&mut own_group, law, &mic);
                    self.apply_positive_xtrafade(&mut own_group, law, mic.xtrafade);
                    self.apply_decay_scale(&mut own_group, law, env);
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
                            choke,
                            release_group,
                            extract,
                            Vec::new(),
                        );
                        shape.apply(&mut group, nb, &velocities);
                        apply_autoattack(&mut group, law);
                        self.zones(
                            &mut group,
                            mt,
                            other,
                            law,
                            (&velocities, None),
                            (keys, &hit),
                            pick,
                        );
                        if !group.zones.is_empty() {
                            self.apply_fade_ratio(&mut group, law, &mic);
                            self.apply_positive_xtrafade(&mut group, law, mic.xtrafade);
                            self.apply_decay_scale(&mut group, law, env);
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
    }

    /// Returns the shared per-pad [`ir::VoiceGroup`] index, creating or
    /// configuring one when `laws.maxpoly > 0` (per-pad across all layers and
    /// mics, with `per_note = true` and `polytime` fade).
    fn pad_voice_group(&mut self, pad: &str, laws: &PadLaws) -> Option<usize> {
        let existing = self.pad_voice_groups.get(pad).copied();
        let Some(maxpoly) = laws.maxpoly.filter(|&p| p > 0) else {
            return existing;
        };
        let vg = match existing {
            Some(i) => i,
            None => {
                let i = self.inst.voice_groups.len();
                self.inst.voice_groups.push(ir::VoiceGroup {
                    fade_ms: 0.0,
                    ..ir::VoiceGroup::DEFAULT
                });
                self.pad_voice_groups.insert(pad.to_owned(), i);
                i
            }
        };
        if let Some(v) = self.inst.voice_groups.get_mut(vg) {
            v.voices = maxpoly;
            v.per_note = true;
            if v.fade_ms == 0.0 {
                let poly_s = laws
                    .polytime
                    .filter(|&t| t > 0.0)
                    .unwrap_or(DEFAULT_POLYTIME_S);
                v.fade_ms = (poly_s * 1000.0) as f32;
            }
        }
        Some(vg)
    }

    /// `layer`'s takes in mic `mt` as zones of `group` on `keys`, answering
    /// `velocities`: one cycle slot per take, its first take alone without
    /// `H`, or each take on its own share of `split` without `H` and `S`.
    #[allow(clippy::too_many_arguments)]
    fn zones(
        &mut self,
        group: &mut ir::Group,
        mt: &MicTakes<'_>,
        layer: &Layer<'_>,
        laws: &PadLaws,
        (velocities, split): (&RangeInclusive<u8>, Option<&[TakeRange]>),
        (keys, hit): (&[u8], &str),
        pick: laws::Pick,
    ) {
        let slots = if pick.cycle || split.is_some() {
            layer.takes.len()
        } else {
            1
        };
        let offset_s = if laws.fade != Some(0.0) {
            laws.offset.filter(|&o| o > 0.0)
        } else {
            None
        };
        let seed = laws.randomseed.unwrap_or(laws::DEFAULT_SEED);
        let order = laws::take_order(slots, pick.cycle && pick.random && split.is_none(), seed);
        for (slot, take_idx) in order.into_iter().enumerate() {
            let Some(stat) = layer.takes.get(take_idx) else {
                continue;
            };
            let Some(velocities) =
                split.map_or(Some(velocities.clone()), |s| s.get(slot).cloned().flatten())
            else {
                continue;
            };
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
            let (frames, rate) = self
                .inst
                .samples
                .get(sample)
                .map_or((0, 44_100), |s| (s.frames, s.rate));
            let start = offset_s.map_or(0, |o| ((o * f64::from(rate)).round() as u64).min(frames));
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
                    start,
                    end: frames,
                    start_mod: 0,
                    loops: Vec::new(),
                    one_shot: false,
                    reverse: laws.reverse == Some(true),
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
    /// there: a muted mic, or bleed (a mic that is not the pad's own) that is
    /// silent (`nobleed`, `leakvol 0`, a zero `leakvolume`, bleed turned off).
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
        let mut level = pad.laws.pvolume.unwrap_or(1.0) * pad.laws.volume.unwrap_or(1.0);
        if let Some((_, l)) = pad.laws.leakvolume.iter().find(|(m, _)| m == mic) {
            level *= l;
        }
        let ch = self.channel(mic);
        let ambient = self
            .kit
            .mics
            .iter()
            .any(|m| m.name == mic && (m.ambient || m.roomtime.is_some_and(|t| t > 0.0)));
        if !close {
            let ch = ch.as_ref()?;
            let bleed = if ch.nobleed { 0.0 } else { ch.leakvol };
            if bleed <= 0.0 {
                return None;
            }
            level *= bleed;
            if !ambient {
                level *= position.adjust.bleed * self.kit.overall.bleed;
            }
            // A silent bleed voice would still stream its takes.
            if level.abs() <= SILENT_GAIN {
                return None;
            }
        }
        let xtrafade = ch.map_or(0.0, |c| c.xtrafade);
        Some(MicLevel {
            gain: level,
            invert: names(&pad.laws.phasemic),
            close,
            ambient: ambient && !close,
            xtrafade,
        })
    }

    /// Applies `faderatio` (fade measured as fraction of sample duration) and
    /// `fadeonset` (hold delay before `AtStart` decay) once zones are populated.
    fn apply_fade_ratio(&self, group: &mut ir::Group, laws: &PadLaws, mic: &MicLevel) {
        let ratio_dur = laws
            .faderatio
            .is_some_and(|v| v != 0.0)
            .then(|| {
                let (sum, count) = group.zones.iter().fold((0.0, 0usize), |(s, c), z| {
                    let dur = self.inst.samples.get(z.sample).map_or(0.0, |smp| {
                        if smp.rate > 0 {
                            smp.frames as f64 / f64::from(smp.rate)
                        } else {
                            0.0
                        }
                    });
                    (s + dur, c + 1)
                });
                if count > 0 { sum / count as f64 } else { 0.0 }
            })
            .filter(|&d| d > 0.0);
        let need_onset = laws.fadeonset.is_some_and(|o| o > 0.0);
        if ratio_dur.is_none() && !need_onset {
            return;
        }
        match fade(laws) {
            Fade::None => {}
            Fade::NoteOff(t) | Fade::Aftertouch(t) => {
                let (onset, secs) = laws::fade_seconds_with_ratio(
                    t,
                    laws.fadeonset,
                    laws.faderelaxtime,
                    laws.fadexambient,
                    mic.ambient,
                    mic.xtrafade,
                    ratio_dur,
                );
                group.envelope.release = secs as f32;
                group.envelope.release_delay = onset as f32;
            }
            Fade::AtStart(t) => {
                let (onset, secs) = laws::fade_seconds_with_ratio(
                    t,
                    laws.fadeonset,
                    laws.faderelaxtime,
                    laws.fadexambient,
                    mic.ambient,
                    mic.xtrafade,
                    ratio_dur,
                );
                if onset > 0.0 {
                    group.envelope.hold += onset as f32;
                }
                group.envelope.decay = secs as f32;
            }
        }
    }

    /// Positive `xtrafade` starts a linear fade to silence at hit start over
    /// `xtrafade` times the pitched sample length (B14) `[ref]`. When a start
    /// fade is already set, the shorter fade wins.
    fn apply_positive_xtrafade(&self, group: &mut ir::Group, laws: &PadLaws, xtrafade: f64) {
        if xtrafade <= 0.0 {
            return;
        }
        let mut sum_frames = 0.0f64;
        let mut count = 0usize;
        let mut rate = 0u32;
        for z in &group.zones {
            if let Some(smp) = self.inst.samples.get(z.sample)
                && smp.frames > 1
                && smp.rate > 0
            {
                sum_frames += smp.frames as f64;
                rate = smp.rate;
                count += 1;
            }
        }
        if count == 0 || rate == 0 {
            return;
        }
        let mean_frames = (sum_frames / count as f64).round() as u64;
        let Some(cut) = laws::xtrafade_seconds(mean_frames, rate, laws.effective_pitch(), xtrafade)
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

    /// The player's decay scale: every fade to silence the group has runs
    /// `env` times as long, and under 1 a hit also fades out over that share
    /// of its sample.
    fn apply_decay_scale(&self, group: &mut ir::Group, laws: &PadLaws, env: f64) {
        if env == 1.0 {
            return;
        }
        group.envelope.release *= env as f32;
        if group.envelope.sustain == 0.0 {
            group.envelope.decay *= env as f32;
        }
        if env < 1.0 {
            self.apply_positive_xtrafade(group, laws, env);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn group(
        &self,
        name: &str,
        laws: &PadLaws,
        bus: usize,
        mic: &MicLevel,
        (voice_group, off_by): (Option<usize>, &[usize]),
        release_group: Option<u32>,
        extract: Option<[[f32; 2]; 2]>,
        start: Vec<(ir::Join, ir::StartRule)>,
    ) -> ir::Group {
        let mut envelope = ir::Envelope::GATE;
        let (mut one_shot, mut pressure_stop) = (true, None);
        let env_enabled = laws.fade != Some(0.0);
        if env_enabled {
            if let Some(a) = laws.attack.filter(|&v| v > 0.0) {
                envelope.attack = a as f32;
            }
            if let Some(h) = laws.sustaintime.filter(|&v| v > 0.0) {
                envelope.hold = h as f32;
            }
            if let Some(d) = laws.decay.filter(|&v| v > 0.0) {
                envelope.decay = d as f32;
            }
            if let Some(s) = laws.sustain {
                envelope.sustain = s.clamp(0.0, 1.0) as f32;
            }
        }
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
        if let Some(m) = extract {
            inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Matrix(m),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
        }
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
            tune: laws.effective_pitch().map_or(0.0, |p| 12.0 * p.log2()),
            keytrack: 0.0,
            envelope,
            one_shot,
            pressure_stop,
            release_group,
            start,
            polyphony: None,
            bus,
            voice_group,
            off_by: off_by.to_vec(),
            inserts,
            relays: {
                let raw_pad = name.split(' ').next().unwrap_or(name);
                let pad_name = raw_pad.rsplit('→').next().unwrap_or(raw_pad);
                self.relays(pad_name, laws)
            },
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

    /// Translates `aftertouchrelay` / `noteoffrelay` + `aftertoucher <pad>`
    /// into IR [`ir::Relay`] rules, applying `TailMute` `TRANSMUTE` `loss` /
    /// `velloss` velocity attenuation when configured (B14, B15).
    fn relays(&self, pad_name: &str, laws: &PadLaws) -> Vec<ir::Relay> {
        let on_at = laws.aftertouchrelay == Some(true);
        let on_off = laws.noteoffrelay == Some(true);
        if !on_at && !on_off {
            return Vec::new();
        }
        let Some(target) = laws.aftertoucher.as_deref() else {
            return Vec::new();
        };
        let Some((key, resolved_pad)) = self.relay_target(target) else {
            return Vec::new();
        };
        let velocity_scale = self.relay_transmute_velocity_scale(pad_name, target, resolved_pad);
        let mut out = Vec::new();
        if on_at {
            out.push(ir::Relay {
                on: ir::RelayOn::Aftertouch {
                    threshold: GRAB_PRESSURE,
                },
                key,
                velocity: None,
                velocity_scale,
            });
        }
        if on_off {
            out.push(ir::Relay {
                on: ir::RelayOn::NoteOff,
                key,
                velocity: None,
                velocity_scale,
            });
        }
        out
    }

    /// Finds any active `TRANSMUTE` group governing `pad_name -> target` and
    /// computes its [`ir::Relay::velocity_scale`] multiplier from `loss` / `velloss`.
    fn relay_transmute_velocity_scale(
        &self,
        pad_name: &str,
        target: &str,
        resolved_pad: &str,
    ) -> Option<f32> {
        for g in &self.kit.groups {
            if g.kind.as_deref() != Some("TRANSMUTE")
                || g.other.iter().any(|n| n.key() == "inactive")
            {
                continue;
            }
            if g.transmute_meta.loss.is_none() && g.transmute_meta.velloss.is_none() {
                continue;
            }
            let mentions_target =
                !target.eq_ignore_ascii_case(resolved_pad) && self.group_mentions(g, target, 0);
            let links_pair = self.group_mentions(g, pad_name, 0)
                && (self.group_mentions(g, target, 0) || self.group_mentions(g, resolved_pad, 0));
            if (mentions_target || links_pair)
                && let Some(scale) =
                    laws::relay_velocity_scale(g.transmute_meta.loss, g.transmute_meta.velloss)
            {
                return Some(scale);
            }
        }
        None
    }

    fn group_mentions(&self, group: &crate::config::PadGroup, want: &str, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        for m in &group.members {
            if m.eq_ignore_ascii_case(want) {
                return true;
            }
            if m != &group.name
                && let Some(sub) = self.kit.groups.iter().find(|g| g.name == *m)
                && self.group_mentions(sub, want, depth + 1)
            {
                return true;
            }
        }
        false
    }

    /// Resolves an `aftertoucher` target pad name to `(first_midi_key, pad_name)`,
    /// following `soundsource` indirections (such as `TailMute` tail pads).
    fn relay_target<'b>(&'b self, target: &'b str) -> Option<(u8, &'b str)> {
        let mut cur = target;
        for _ in 0..4 {
            if let Some(p) = self
                .kit
                .pads
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(cur))
                && let Some(&key) = p.notes.first()
            {
                return Some((key, p.name.as_str()));
            }
            if let Some((_, src)) = self
                .kit
                .pad_sources
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(cur))
            {
                cur = src.as_str();
                continue;
            }
            break;
        }
        None
    }

    fn relay_target_key(&self, target: &str) -> Option<u8> {
        self.relay_target(target).map(|(k, _)| k)
    }

    fn report_laws(&mut self, pad: &KitPad, pick: laws::Pick, borrows: bool) {
        for n in &pad.laws.uncarried {
            self.notes.ignored(&format!("pad.{}", n.key()), &pad.name);
        }
        if pad.laws.sendnoteoff == Some(true) {
            self.notes.add(
                ir::Impact::Cosmetic,
                "MIDI-out sendnoteoff not carried",
                &pad.name,
            );
        }
        if (pad.laws.aftertouchrelay == Some(true) || pad.laws.noteoffrelay == Some(true))
            && pad
                .laws
                .aftertoucher
                .as_deref()
                .and_then(|t| self.relay_target_key(t))
                .is_none()
        {
            self.notes.add(
                ir::Impact::Latent,
                "relay target pad has no sounding MIDI key",
                format!(
                    "{} -> {}",
                    pad.name,
                    pad.laws.aftertoucher.as_deref().unwrap_or("(none)")
                ),
            );
        }
        if !borrows && pick.borrow {
            self.notes.add(
                ir::Impact::Cosmetic,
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
    fn distributions(&mut self) -> BTreeSet<(usize, &'a str)> {
        let mut routed = BTreeSet::new();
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
            let trig_pads: Vec<_> = chokes::resolve(&trig.name, groups, &pads)
                .into_iter()
                .filter_map(|n| kit.pads.iter().find(|p| p.name == n && !p.notes.is_empty()))
                .collect();
            if trig_pads.is_empty() {
                self.notes.add(
                    ir::Impact::Cosmetic,
                    "distribution without a mapped trigger",
                    &d.name,
                );
                continue;
            }
            let ctrl_pads = chokes::resolve(&ctrl.name, groups, &pads);
            let ctrl_pad_objs: Vec<&KitPad> = kit
                .pads
                .iter()
                .filter(|p| ctrl_pads.contains(&p.name))
                .collect();
            let cc = ctrl_pad_objs.iter().find_map(|p| {
                p.internal.iter().find_map(|&n| {
                    let controlled_cc = kit
                        .controlled
                        .iter()
                        .find(|(k, _)| *k == n)
                        .map(|&(_, cc)| cc)?;
                    // In SD2/SD3 presets, `n 132 132 CC1` binds internal
                    // note 132 (`128 + HAT_CC`) to both its native CC 4 and
                    // Mod Wheel (`CC1`); preserve native CC 4 for that case
                    // while honoring any explicit non-CC1 controller binding.
                    if n == 128 + u16::from(HAT_CC) && controlled_cc == 1 {
                        Some(HAT_CC)
                    } else {
                        Some(controlled_cc)
                    }
                })
            });
            let Some(cc) = cc else {
                self.notes.add(
                    ir::Impact::Latent,
                    "controller distribution without a controller",
                    &d.name,
                );
                continue;
            };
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
            let transform = ctrl_pad_objs.iter().find_map(|p| {
                let has = p.laws.lo.is_some()
                    || p.laws.hi.is_some()
                    || p.laws.lim.is_some()
                    || p.laws.curve.is_some();
                has.then(|| laws::CtrlTransform {
                    lo: p.laws.lo.unwrap_or(0.0),
                    hi: p.laws.hi.unwrap_or(127.0),
                    lim: p.laws.lim.unwrap_or(127.0),
                    curve: p.laws.curve.clone(),
                })
            });
            if d.name.eq_ignore_ascii_case("hats") || cc == HAT_CC {
                let curve =
                    transform
                        .as_ref()
                        .map_or_else(ir::HatCurve::default, |t| ir::HatCurve {
                            lo: t.lo.round().clamp(0.0, 127.0) as u8,
                            hi: t.hi.round().clamp(0.0, 127.0) as u8,
                            lim: t.lim.round().clamp(0.0, 127.0) as u8,
                            gamma: 1.0,
                            high_is_closed: map.maps.is_sorted_by(|a, b| a >= b),
                        });
                let closed_threshold = map
                    .maps
                    .first()
                    .map_or(105, |v| v.round().clamp(0.0, 127.0) as u8);
                let (splash_enabled, splash_sensitivity) =
                    kit.hats_splash.map_or((false, 0.65), |(on, s)| {
                        let norm = if s > 1.0 { s / 100.0 } else { s };
                        (on, (norm as f32).clamp(0.0, 1.0))
                    });
                self.inst.hat_control = Some(ir::HatControl {
                    cc,
                    curve,
                    transmute_enabled: d.distribution_meta.transmute || d.crossfade.is_some(),
                    transmute_crossfade_ms: (d.crossfade.or(d.fade).unwrap_or(0.035) * 1000.0)
                        as f32,
                    transmute_loss_db: d.transmute_meta.loss.unwrap_or(3.0) as f32,
                    transmute_match_phase: d.transmute_meta.match_phase,
                    chick_enabled: false,
                    chick_key: 44,
                    closed_threshold,
                    splash_enabled,
                    splash_key: 46,
                    splash_sensitivity,
                    held_grab_threshold: GRAB_PRESSURE,
                });
            }
            let ranges = laws::map_ranges_transformed(&map.maps, transform.as_ref());
            for (member, cc_runs) in d.members.iter().zip(ranges) {
                for target_name in chokes::resolve(member, groups, &pads) {
                    let Some(target) = kit.pads.iter().find(|p| p.name == target_name) else {
                        continue;
                    };
                    if target.laws.nosound == Some(true) || target.laws.dummy == Some(true) {
                        continue;
                    }
                    let before = self.inst.groups.len();
                    for t in &trig_pads {
                        for range in &cc_runs {
                            self.pad(
                                t,
                                target,
                                &t.notes,
                                Some(ir::StartRule::Controller {
                                    cc,
                                    range: range.clone(),
                                }),
                            );
                        }
                    }
                    if self.inst.groups.len() > before {
                        routed.insert((target.position, target.name.as_str()));
                    }
                }
            }
        }
        routed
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
                        // The library's own rule, not a loss.
                        ir::Impact::Cosmetic,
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
    /// Whether this mic is a close mic of the pad (uses first-bank sends);
    /// false means bleed (uses second-bank sends).
    close: bool,
    /// An ambience mic the pad is not close in: fades run `fadexambient` longer.
    ambient: bool,
    /// Channel `xtrafade`: negative extends fades by `-xtrafade` s; positive
    /// cuts every hit from start to silence over `xtrafade` of its length (B14).
    xtrafade: f64,
}

/// Polyphonic aftertouch strictly above this (`65..=127`) ends a
/// `blocknoteoff 1` pad's hits (B14, the cymbal grab) `[ref]`.
pub const GRAB_PRESSURE: u8 = 64;

/// Bleed at or under this linear gain (-100 dB) starts no voice.
const SILENT_GAIN: f64 = 1e-5;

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

/// Parses SD2/SD3 bus sidechain names into a 0-based bus pair index:
/// - `"Bus 16"` -> pair `15` (1-based pair index matching `format!("Bus {}", p + 1)`)
/// - `"Bus 15/16"` -> pair `7` (1-based mono channel halves `2p + 1` / `2p + 2`).
fn parse_bus_pair_name(name: &str) -> Option<u32> {
    let trimmed = name.trim();
    let rest = trimmed
        .strip_prefix("Bus ")
        .or_else(|| trimmed.strip_prefix("bus "))
        .or_else(|| trimmed.strip_prefix("BUS "))?
        .trim();
    if let Some((a, b)) = rest.split_once('/') {
        let lo: u32 = a.trim().parse().ok()?;
        let hi: u32 = b.trim().parse().ok()?;
        if lo >= 1 && hi == lo + 1 && lo % 2 == 1 {
            return Some((lo - 1) / 2);
        }
        return None;
    }
    let one_based: u32 = rest.parse().ok()?;
    one_based.checked_sub(1)
}

/// Applies Toontrack MHE (`autoattack*`) envelope attack shaping to `group`
/// as an auxiliary one-shot breakpoint volume ramp from `autoattacklevel` to
/// `1.0` over `autoattacktime`, shaped by `autoattack`, without disturbing the
/// main amp envelope's explicit `attack`, choke release, or `fadetime`.
fn apply_autoattack(group: &mut ir::Group, laws: &PadLaws) {
    let enabled = match laws.autoattackctrl {
        Some(false) => false,
        Some(true) => true,
        None => laws.autoattacktime.is_some_and(|t| t > 0.0),
    };
    if !enabled {
        return;
    }
    let Some(time_s) = laws.autoattacktime.filter(|&t| t > 0.0) else {
        return;
    };
    let start = laws.autoattacklevel.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
    if start >= 1.0 - 1e-4 {
        return;
    }
    let curve = laws
        .autoattack
        .filter(|&a| a > 0.0)
        .map_or(0.0, |a| ((a - 1.0) * 2.0).clamp(-6.0, 6.0) as f32);
    let Ok(env_idx) = u8::try_from(group.envelopes.len()) else {
        return;
    };
    group.envelopes.push(ir::Breakpoints {
        start,
        points: vec![ir::Breakpoint {
            ms: (time_s * 1000.0) as f32,
            level: 1.0,
            curve,
        }],
        sustain: None,
        loop_from: None,
        stages: false,
    });
    group.mods.push(ir::Mod {
        name: "autoattack".into(),
        slot: 1,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Envelope(env_idx), ir::ParamAddr::Volume, 1.0)
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
    });
}

/// Whether a send carries signal.
fn plays(s: &Send) -> bool {
    s.active && !s.blocked
}

/// The bus pairs a channel's route and `second`-bank sends name.
fn targets(ch: &Channel, second: bool) -> Vec<u32> {
    let mut out: Vec<u32> = ch
        .effective_route()
        .and_then(Route::buss)
        .into_iter()
        .collect();
    out.extend(
        ch.sends
            .iter()
            .filter(|s| plays(s) && s.second == second)
            .map(|s| s.pair),
    );
    out
}

/// Whether `ch`'s bleed sends (the second bank) feed each defined pair as its
/// own sends do: only then can close and bleed voices share one bus.
fn bleed_sends_match(ch: &Channel, defined_pairs: &BTreeSet<u32>) -> bool {
    let bank = |second: bool| -> BTreeMap<u32, (u64, SendTap, u64)> {
        ch.sends
            .iter()
            .filter(|s| plays(s) && s.second == second && defined_pairs.contains(&s.pair))
            .map(|s| (s.pair, (s.volume.to_bits(), s.tap, s.pan.to_bits())))
            .collect()
    };
    bank(false) == bank(true)
}

/// Whether stereo-pair right half `r` carries independent FX, route, or sends
/// that cannot be represented on a single collapsed stereo bus with `l`.
///
/// In SD2/SD3 presets, stereo-linked effects live on the left half (`Oh`,
/// `buss 2p`) while the right half has `effects: []` and omitted `route`.
fn right_differs(l: &Channel, r: &Channel) -> bool {
    (!r.effects.is_empty() && r.effects != l.effects)
        || (r.effective_route().is_some() && r.effective_route() != l.effective_route())
        || (!r.sends.is_empty() && sends_differ(l, r))
}

fn sends_differ(l: &Channel, r: &Channel) -> bool {
    let map = |ch: &Channel| -> BTreeMap<(u32, bool), (u64, SendTap)> {
        ch.sends
            .iter()
            .filter(|s| plays(s))
            .map(|s| ((s.pair, s.second), (s.volume.to_bits(), s.tap)))
            .collect()
    };
    map(l) != map(r)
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
