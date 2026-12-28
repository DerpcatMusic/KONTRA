use super::*;

impl Rack {
    #[must_use]
    pub fn meters(&self) -> Meters {
        self.channels.meters.take()
    }

    #[must_use]
    pub fn stats(&self) -> Option<Stats> {
        self.channels.stats.take()
    }

    pub(super) fn mix_of(&self, part: usize) -> Mix {
        self.parts
            .get(part)
            .and_then(|p| p.as_ref().map(|p| p.mix))
            .unwrap_or(Mix::DEFAULT)
    }

    pub(super) fn silent(&self, part: usize) -> bool {
        let soloed = self.parts.iter().flatten().any(|p| p.solo);
        self.parts
            .get(part)
            .and_then(Option::as_ref)
            .is_some_and(|p| p.mute || (soloed && !p.solo))
    }

    pub(super) fn resend_mix(&mut self) {
        for part in 0..MAX_PARTS {
            if let Some(Some(p)) = self.parts.get(part) {
                let (generation, mix) = (
                    p.script.generation,
                    Mix {
                        silent: self.silent(part),
                        ..p.mix
                    },
                );
                self.send(Command::Mix {
                    part,
                    generation,
                    mix,
                });
            }
        }
    }

    pub fn set_macro(&mut self, n: usize, target: Option<MacroTarget>) {
        self.send(Command::Macro { n, target });
    }

    pub(super) fn send(&mut self, command: Command) {
        if !self.pending.is_empty() {
            self.pending.push_back(command);
        } else if let Err(c) = self.channels.commands.send(command) {
            self.pending.push_back(c);
        }
    }

    /// Applies a live Editor Mode operation on `part`, returning `(is_rt_lane, swap_revision)`.
    pub fn apply_edit(
        &mut self,
        part: usize,
        tx_id: u64,
        forward: kontra_protocol::edit::EditOp,
        inverse: kontra_protocol::edit::EditOp,
    ) -> Option<(bool, Option<u64>)> {
        self.apply_edit_live(part, tx_id, forward, inverse)
    }

    pub fn undo_edit(&mut self, part: usize) -> Option<kontra_protocol::edit::EditOp> {
        self.undo_edit_live(part)
    }

    pub fn redo_edit(&mut self, part: usize) -> Option<kontra_protocol::edit::EditOp> {
        self.redo_edit_live(part)
    }

    pub fn toggle_ab(&mut self, part: usize) -> Option<bool> {
        self.toggle_ab_live(part)
    }

    pub fn save_delta_toml(&self, part: usize) -> Option<Result<String, String>> {
        Some(
            self.parts
                .get(part)?
                .as_ref()?
                .editor_state
                .save_delta_toml(),
        )
    }

    #[must_use]
    pub fn editor_revision(&self, part: usize) -> Option<(u64, usize)> {
        let p = self.parts.get(part)?.as_ref()?;
        let plan_ptr = p.plan.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize);
        Some((p.editor_state.revision, plan_ptr))
    }

    #[must_use]
    pub fn editor_snapshot(&self, part: usize) -> Option<kontra_protocol::edit::EditorSnapshot> {
        self.build_editor_snapshot(part)
    }

    /// Lightweight live Perform projection (macros, playable key range, group names,
    /// and keyswitch-backed articulations) available immediately on load without
    /// opening Edit or cloning every zone.
    #[must_use]
    pub fn perform_projection(&self, part: usize) -> Option<crate::state::PerformProjection> {
        self.build_perform_projection(part)
    }

    /// Clones loaded `part` into the first free rack slot with independent state.
    ///
    /// # Errors
    /// Returns [`crate::Error::NoFreePart`] when the rack is full or `part` is empty,
    /// or propagates loader errors from restoring the cloned state.
    pub fn duplicate_part(&mut self, part: usize) -> Result<usize, crate::Error> {
        let dest = self.free().ok_or(crate::Error::NoFreePart)?;
        let Some(mut saved) = self.save_part(part) else {
            return Err(crate::Error::NoFreePart);
        };
        saved.part = dest;
        saved.solo = false;
        let ids: Vec<crate::state::SavedId> = std::iter::once(&saved.path)
            .chain(saved.preset.as_ref())
            .filter_map(|p| crate::relink::identify(&self.libraries, p))
            .collect();
        self.restore_part(&saved, &ids)?;
        Ok(dest)
    }

    /// Triggers a keyswitch MIDI note on `part`'s listening channel and syncs any
    /// radio-exclusive keyswitch widgets on the part's live view.
    pub fn trigger_articulation(&mut self, part: usize, keyswitch: u8) -> bool {
        let channel = {
            let Some(p) = self.parts.get(part).and_then(Option::as_ref) else {
                return false;
            };
            p.mix.channel
        };
        const EDITOR_PORT: u8 = 255;
        let (port, ch) = if channel == 0 {
            (EDITOR_PORT, 0u8)
        } else {
            let c = channel - 1;
            (c / 16, c % 16)
        };
        let key = keyswitch.min(127);
        self.play_part(
            part,
            Event::NoteOn {
                note: HostNote {
                    port,
                    channel: ch,
                    key,
                    id: -1,
                    clap: false,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        );
        self.play_part(
            part,
            Event::NoteOff(HostPattern {
                port: i32::from(port),
                channel: i32::from(ch),
                key: i32::from(key),
                id: -1,
                clap: false,
            }),
        );
        if let Some(Some(p)) = self.parts.get_mut(part)
            && let Some(view) = p.view.as_mut()
        {
            view.sync_active_keyswitch(key);
        }
        true
    }

    /// Live per-slot FX gain-reduction telemetry (`<= 0.0 dB`) from the audio thread's
    /// latest zero-alloc `EditFrame` readback for `part`.
    #[must_use]
    pub fn effect_meters(&self, part: usize) -> Vec<kontra_protocol::edit::EffectMeterSample> {
        self.build_effect_meters(part)
    }

    /// Live gain-reduction telemetry (`<= 0.0 dB`) for one specific FX `(rack, slot)`.
    #[must_use]
    pub fn effect_meter(
        &self,
        part: usize,
        rack: kontra_protocol::edit::EditorRack,
        slot: u8,
    ) -> Option<kontra_protocol::edit::EffectMeterSample> {
        self.build_effect_meter(part, rack, slot)
    }
}

pub(super) fn saves(vars: &[crate::persist::Vars], slot: u8, id: i32) -> bool {
    vars.get(usize::from(slot))
        .map(|v| v.vars.as_slice())
        .unwrap_or_default()
        .iter()
        .any(|v| v.control == Some(id) && !v.instrument)
}
