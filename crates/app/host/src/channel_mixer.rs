//! Control-thread state for the rack's 16 stereo mixer channels (`Ch 1`..`Ch 16`)
//! and Master channel: volume, pan, mute/solo, routing (`Direct` vs `Master`),
//! up to [`MAX_INSERTS`] live insert FX per channel, parameter reflection for the
//! compact mixer FX UI, off-thread [`EffectRack`] builds, and project persistence.

use kontra_engine::{EffectRack, ir};
use kontra_protocol::MIXER_CHANNELS;
use kontra_protocol::mixer::{
    ChannelMode, ChannelRoute, ConsoleChannel, ConsoleMixer, ConsoleTarget, FxParam, InsertSlot,
    SlotChoice,
};

use crate::mixer::MAX_INSERTS;
use crate::state::{SavedConsoleChannel, SavedConsoleSlot};

const FLOOR_DB: f32 = -60.0;
const CEIL_DB: f32 = 12.0;

/// Reflects all editable DSP parameters of `effect` into protocol [`FxParam`]s.
#[must_use]
pub fn reflect_slot_params(effect: &ir::Effect) -> Vec<FxParam> {
    let mut buf =
        [kontra_engine::edit::EditParamLive::default(); kontra_engine::edit::MAX_EFFECT_PARAMS];
    let count = kontra_engine::edit::reflect_effect_params(effect, &mut buf);
    buf.iter()
        .take(usize::from(count))
        .map(|p| FxParam {
            id: p.id,
            name: p.name.to_owned(),
            norm: p.norm,
            default_norm: p.default_norm,
            display: p.unit.format(p.phys),
        })
        .collect()
}

/// Converts dB (`-60..=12`) to linear gain (`<= -60 dB` is exact silence `0.0`).
#[must_use]
pub fn db_to_linear(db: f32) -> f32 {
    if db <= FLOOR_DB {
        0.0
    } else {
        10.0f32.powf(db.clamp(FLOOR_DB, CEIL_DB) / 20.0)
    }
}

/// Resolved audio-thread channel mix parameters for one console channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelMixUpdate {
    pub channel: u8,
    pub gain: f32,
    pub pan: f32,
    pub silent: bool,
    pub route: ChannelRoute,
    pub mode: ChannelMode,
}

#[derive(Clone, Debug)]
struct ChannelState {
    index: u8,
    name: String,
    visible: bool,
    volume_db: f32,
    pan: f32,
    mute: bool,
    solo: bool,
    route: ChannelRoute,
    mode: ChannelMode,
    effects: Vec<Option<ir::Effect>>,
}

impl ChannelState {
    fn channel(index: u8) -> Self {
        Self {
            index,
            name: format!("Ch {}", usize::from(index) + 1),
            // Channel 1 (st.1) is always visible by default; additional channels
            // appear when added via `+ Channel` or when a part routes to them.
            visible: index == 0,
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            // Channel 0 feeds Master -> st.1; channels 1..16 default to Direct
            // (st.2..st.16) when active in the host and fold into Master when
            // running in stereo / standalone mode.
            route: if index == 0 {
                ChannelRoute::Master
            } else {
                ChannelRoute::Direct
            },
            mode: ChannelMode::Stereo,
            effects: Vec::new(),
        }
    }

    fn master() -> Self {
        Self {
            index: 0,
            name: "Master".to_owned(),
            visible: true,
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            route: ChannelRoute::Master,
            mode: ChannelMode::Stereo,
            effects: Vec::new(),
        }
    }

    fn is_default(&self, is_master: bool) -> bool {
        let default_name = if is_master {
            "Master".to_owned()
        } else {
            format!("Ch {}", usize::from(self.index) + 1)
        };
        let default_route = if is_master || self.index == 0 {
            ChannelRoute::Master
        } else {
            ChannelRoute::Direct
        };
        let default_visible = is_master || self.index == 0;
        self.name == default_name
            && self.visible == default_visible
            && self.volume_db.abs() < 1e-4
            && self.pan.abs() < 1e-4
            && !self.mute
            && !self.solo
            && self.route == default_route
            && self.mode == ChannelMode::Stereo
            && self.effects.iter().all(Option::is_none)
    }

    fn trim_trailing_empty(&mut self) {
        while self.effects.last().is_some_and(Option::is_none) {
            self.effects.pop();
        }
    }

    fn to_protocol(&self) -> ConsoleChannel {
        let mut inserts: Vec<InsertSlot> = self
            .effects
            .iter()
            .enumerate()
            .filter_map(|(i, fx)| {
                let slot = u8::try_from(i).ok()?;
                Some(match fx {
                    Some(e) => InsertSlot {
                        slot,
                        name: kontra_engine::edit::effect_kind_name(&e.kind).to_owned(),
                        empty: false,
                        bypassed: e.bypass,
                        rack: None,
                        from: String::new(),
                        params: reflect_slot_params(e),
                    },
                    None => InsertSlot {
                        slot,
                        empty: true,
                        ..InsertSlot::default()
                    },
                })
            })
            .collect();
        if self.effects.len() < MAX_INSERTS
            && !inserts.iter().any(|s| s.empty)
            && let Ok(slot) = u8::try_from(self.effects.len())
        {
            inserts.push(InsertSlot {
                slot,
                empty: true,
                ..InsertSlot::default()
            });
        }
        ConsoleChannel {
            index: self.index,
            name: self.name.clone(),
            visible: self.visible,
            volume_db: self.volume_db,
            pan: self.pan,
            mute: self.mute,
            solo: self.solo,
            route: self.route,
            mode: self.mode,
            inserts,
        }
    }

    fn build_rack(&self, rate: u32) -> Option<Box<EffectRack>> {
        if self.effects.iter().all(Option::is_none) {
            return None;
        }
        Some(Box::new(EffectRack::new(&self.effects, rate, &[])))
    }

    fn to_saved(&self) -> SavedConsoleChannel {
        let slots = self
            .effects
            .iter()
            .enumerate()
            .filter_map(|(i, fx)| {
                let e = fx.as_ref()?;
                let slot = u8::try_from(i).ok()?;
                let params: Vec<(u16, f32)> = reflect_slot_params(e)
                    .into_iter()
                    .map(|p| (p.id, p.norm))
                    .collect();
                Some(SavedConsoleSlot {
                    slot,
                    kind: kontra_engine::edit::effect_kind_name(&e.kind).to_owned(),
                    bypassed: e.bypass,
                    params,
                })
            })
            .collect();
        SavedConsoleChannel {
            index: self.index,
            name: self.name.clone(),
            visible: self.visible,
            volume_db: self.volume_db,
            pan: self.pan,
            mute: self.mute,
            solo: self.solo,
            route: self.route,
            mode: self.mode,
            slots,
        }
    }

    fn load_saved(&mut self, saved: &SavedConsoleChannel, is_master: bool) {
        if !saved.name.trim().is_empty() {
            self.name = saved.name.clone();
        }
        self.visible = is_master || self.index == 0 || saved.visible;
        self.volume_db = saved.volume_db.clamp(FLOOR_DB, CEIL_DB);
        self.pan = saved.pan.clamp(-1.0, 1.0);
        self.mute = saved.mute;
        self.solo = saved.solo;
        self.route = if is_master || self.index == 0 {
            ChannelRoute::Master
        } else {
            saved.route
        };
        self.mode = saved.mode;
        self.effects.clear();
        for s in &saved.slots {
            let slot_idx = usize::from(s.slot);
            if slot_idx >= MAX_INSERTS {
                continue;
            }
            let Some(mut effect) = crate::kinds::unit(&s.kind, ir::RackAt::MainBus) else {
                continue;
            };
            effect.bypass = s.bypassed;
            for &(param, norm) in &s.params {
                let _ = kontra_engine::edit::apply_effect_param_norm(&mut effect, param, norm);
            }
            if self.effects.len() <= slot_idx {
                self.effects.resize(slot_idx + 1, None);
            }
            if let Some(dst) = self.effects.get_mut(slot_idx) {
                *dst = Some(effect);
            }
        }
        self.trim_trailing_empty();
    }
}

/// Control-side state for the 16 rack mixer channels + Master channel.
#[derive(Clone, Debug)]
pub struct ConsoleState {
    channels: Vec<ChannelState>,
    master: ChannelState,
    pub revision: u64,
}

impl Default for ConsoleState {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleState {
    #[must_use]
    pub fn new() -> Self {
        let channels = (0..MIXER_CHANNELS)
            .map(|i| ChannelState::channel(i as u8))
            .collect();
        Self {
            channels,
            master: ChannelState::master(),
            revision: 1,
        }
    }

    fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn target_mut(&mut self, target: ConsoleTarget) -> Option<&mut ChannelState> {
        match target {
            ConsoleTarget::Channel(idx) => self.channels.get_mut(usize::from(idx)),
            ConsoleTarget::Master => Some(&mut self.master),
        }
    }

    fn target(&self, target: ConsoleTarget) -> Option<&ChannelState> {
        match target {
            ConsoleTarget::Channel(idx) => self.channels.get(usize::from(idx)),
            ConsoleTarget::Master => Some(&self.master),
        }
    }

    fn kinds() -> Vec<SlotChoice> {
        crate::kinds::all()
            .iter()
            .enumerate()
            .map_while(|(i, k)| {
                Some(SlotChoice {
                    ty: u16::try_from(i).ok()?,
                    name: k.name.to_owned(),
                    empty: false,
                })
            })
            .collect()
    }

    /// Builds a complete protocol snapshot for the UI.
    #[must_use]
    pub fn snapshot(&self) -> ConsoleMixer {
        ConsoleMixer {
            channels: self
                .channels
                .iter()
                .map(ChannelState::to_protocol)
                .collect(),
            master: self.master.to_protocol(),
            kinds: Self::kinds(),
        }
    }

    /// Reveals the first hidden channel (`Ch 2`..`Ch 16`) and returns its 0-based index.
    pub fn add_channel(&mut self) -> Option<u8> {
        let ch = self.channels.iter_mut().find(|c| !c.visible)?;
        ch.visible = true;
        let idx = ch.index;
        self.bump();
        Some(idx)
    }

    /// Ensures channel `idx` is visible in the console (called when a part routes to it).
    pub fn ensure_visible(&mut self, idx: u8) {
        if let Some(ch) = self.channels.get_mut(usize::from(idx))
            && !ch.visible
        {
            ch.visible = true;
            self.bump();
        }
    }

    /// Hides and resets channel `idx` (`idx > 0`); returns updates if removed.
    pub fn remove_channel(
        &mut self,
        idx: u8,
    ) -> Option<(Vec<ChannelMixUpdate>, Option<Box<EffectRack>>)> {
        if idx == 0 {
            return None;
        }
        let ch = self.channels.get_mut(usize::from(idx))?;
        if !ch.visible {
            return None;
        }
        *ch = ChannelState::channel(idx);
        self.bump();
        Some((self.all_mix_updates(), None))
    }

    pub fn set_volume(&mut self, idx: u8, db: f32) -> Option<ChannelMixUpdate> {
        let db = db.clamp(FLOOR_DB, CEIL_DB);
        let any_solo = self.any_solo();
        let ch = self.channels.get_mut(usize::from(idx))?;
        ch.volume_db = db;
        ch.visible = true;
        let upd = Self::mix_update(ch, any_solo);
        self.bump();
        Some(upd)
    }

    pub fn set_pan(&mut self, idx: u8, pan: f32) -> Option<ChannelMixUpdate> {
        let pan = pan.clamp(-1.0, 1.0);
        let any_solo = self.any_solo();
        let ch = self.channels.get_mut(usize::from(idx))?;
        ch.pan = pan;
        ch.visible = true;
        let upd = Self::mix_update(ch, any_solo);
        self.bump();
        Some(upd)
    }

    pub fn set_mute(&mut self, idx: u8, mute: bool) -> Vec<ChannelMixUpdate> {
        let Some(ch) = self.channels.get_mut(usize::from(idx)) else {
            return Vec::new();
        };
        ch.mute = mute;
        ch.visible = true;
        self.bump();
        self.all_mix_updates()
    }

    pub fn set_solo(&mut self, idx: u8, solo: bool) -> Vec<ChannelMixUpdate> {
        let Some(ch) = self.channels.get_mut(usize::from(idx)) else {
            return Vec::new();
        };
        ch.solo = solo;
        ch.visible = true;
        self.bump();
        self.all_mix_updates()
    }

    pub fn set_route(&mut self, idx: u8, route: ChannelRoute) -> Option<ChannelMixUpdate> {
        let effective = if idx == 0 {
            ChannelRoute::Master
        } else {
            route
        };
        let any_solo = self.any_solo();
        let ch = self.channels.get_mut(usize::from(idx))?;
        ch.route = effective;
        ch.visible = true;
        let upd = Self::mix_update(ch, any_solo);
        self.bump();
        Some(upd)
    }

    pub fn set_mode(&mut self, idx: u8, mode: ChannelMode) -> Option<ChannelMixUpdate> {
        let any_solo = self.any_solo();
        let ch = self.channels.get_mut(usize::from(idx))?;
        ch.mode = mode;
        ch.visible = true;
        let upd = Self::mix_update(ch, any_solo);
        self.bump();
        Some(upd)
    }

    /// Inserts, replaces, or removes an FX slot and builds the new [`EffectRack`] off-thread.
    pub fn swap_fx(
        &mut self,
        target: ConsoleTarget,
        slot: u8,
        ty: Option<u16>,
        rate: u32,
    ) -> Option<Option<Box<EffectRack>>> {
        let slot_idx = usize::from(slot);
        if slot_idx >= MAX_INSERTS {
            return None;
        }
        let effect = match ty {
            Some(ty) => {
                let kind = crate::kinds::all().get(usize::from(ty))?;
                Some(crate::kinds::unit(kind.name, ir::RackAt::MainBus)?)
            }
            None => None,
        };
        let ch = self.target_mut(target)?;
        if effect.is_some() {
            ch.visible = true;
            if ch.effects.len() <= slot_idx {
                ch.effects.resize(slot_idx + 1, None);
            }
            if let Some(dst) = ch.effects.get_mut(slot_idx) {
                *dst = effect;
            }
        } else if let Some(dst) = ch.effects.get_mut(slot_idx) {
            *dst = None;
        }
        ch.trim_trailing_empty();
        let built = ch.build_rack(rate);
        self.bump();
        Some(built)
    }

    /// Toggles bypass on an FX slot in place.
    pub fn set_fx_bypass(&mut self, target: ConsoleTarget, slot: u8, bypassed: bool) -> bool {
        let Some(ch) = self.target_mut(target) else {
            return false;
        };
        let Some(Some(effect)) = ch.effects.get_mut(usize::from(slot)) else {
            return false;
        };
        effect.bypass = bypassed;
        self.bump();
        true
    }

    /// Applies a normalized parameter edit (`0.0..=1.0`) to an FX slot in place.
    pub fn set_fx_param(&mut self, target: ConsoleTarget, slot: u8, param: u16, norm: f32) -> bool {
        let Some(ch) = self.target_mut(target) else {
            return false;
        };
        let Some(Some(effect)) = ch.effects.get_mut(usize::from(slot)) else {
            return false;
        };
        if kontra_engine::edit::apply_effect_param_norm(effect, param, norm).is_none() {
            return false;
        }
        self.bump();
        true
    }

    /// Builds an [`EffectRack`] for `target` at `rate` (used on restore / sample-rate rebuild).
    #[must_use]
    pub fn build_rack(&self, target: ConsoleTarget, rate: u32) -> Option<Box<EffectRack>> {
        self.target(target)?.build_rack(rate)
    }

    #[must_use]
    pub fn all_mix_updates(&self) -> Vec<ChannelMixUpdate> {
        let any_solo = self.any_solo();
        self.channels
            .iter()
            .map(|c| Self::mix_update(c, any_solo))
            .collect()
    }

    fn any_solo(&self) -> bool {
        self.channels.iter().any(|c| c.solo)
    }

    fn mix_update(ch: &ChannelState, any_solo: bool) -> ChannelMixUpdate {
        ChannelMixUpdate {
            channel: ch.index,
            gain: db_to_linear(ch.volume_db),
            pan: ch.pan,
            silent: ch.mute || (any_solo && !ch.solo),
            route: ch.route,
            mode: ch.mode,
        }
    }

    /// Serializes all non-default channels + Master channel for project save.
    #[must_use]
    pub fn to_saved(&self) -> (Vec<SavedConsoleChannel>, Option<SavedConsoleChannel>) {
        let channels = self
            .channels
            .iter()
            .filter(|c| !c.is_default(false))
            .map(ChannelState::to_saved)
            .collect();
        let master = (!self.master.is_default(true)).then(|| self.master.to_saved());
        (channels, master)
    }

    /// Restores channels + Master from saved project state.
    pub fn restore(
        &mut self,
        channels: &[SavedConsoleChannel],
        master: Option<&SavedConsoleChannel>,
    ) {
        self.channels = (0..MIXER_CHANNELS)
            .map(|i| ChannelState::channel(i as u8))
            .collect();
        self.master = ChannelState::master();
        for saved in channels {
            if let Some(dst) = self.channels.get_mut(usize::from(saved.index)) {
                dst.load_saved(saved, false);
            }
        }
        if let Some(m) = master {
            self.master.load_saved(m, true);
        }
        self.bump();
    }
}
