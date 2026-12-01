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
        let p = self.parts.get_mut(part)?.as_mut()?;
        p.modified = true;
        Some(p.editor_state.apply(tx_id, forward, inverse))
    }

    pub fn undo_edit(&mut self, part: usize) -> Option<kontra_protocol::edit::EditOp> {
        self.parts
            .get_mut(part)?
            .as_mut()?
            .editor_state
            .history
            .undo()
    }

    pub fn redo_edit(&mut self, part: usize) -> Option<kontra_protocol::edit::EditOp> {
        self.parts
            .get_mut(part)?
            .as_mut()?
            .editor_state
            .history
            .redo()
    }

    pub fn toggle_ab(&mut self, part: usize) -> Option<bool> {
        Some(
            self.parts
                .get_mut(part)?
                .as_mut()?
                .editor_state
                .history
                .toggle_ab(),
        )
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
    pub fn editor_snapshot(&self, part: usize) -> Option<kontra_protocol::edit::EditorSnapshot> {
        use kontra_protocol::edit::{EditorGroup, EditorSnapshot, EditorZone};
        let p = self.parts.get(part)?.as_ref()?;
        let h = &p.editor_state.history;
        let mut snap = EditorSnapshot {
            part: u8::try_from(part).unwrap_or(0),
            library_name: p.name.clone(),
            can_undo: h.can_undo(),
            can_redo: h.can_redo(),
            undo_label: h.undo_label().to_owned(),
            redo_label: h.redo_label().to_owned(),
            ab_original: h.is_ab_original(),
            delta_count: h.delta_count(),
            override_count: p.editor_state.overrides.count(),
            ..EditorSnapshot::default()
        };
        if let Some(plan) = p.plan.as_deref() {
            snap.groups = plan
                .groups
                .iter()
                .enumerate()
                .map(|(i, g)| EditorGroup {
                    index: i,
                    name: g.name.clone(),
                    zone_count: plan.zones.iter().filter(|z| z.group as usize == i).count(),
                    ..EditorGroup::default()
                })
                .collect();
            snap.zones = plan
                .zones
                .iter()
                .enumerate()
                .map(|(i, z)| EditorZone {
                    group: z.group as usize,
                    index: i,
                    sample_name: format!("Zone {}", i + 1),
                    key_lo: *z.keys.start(),
                    key_hi: *z.keys.end(),
                    vel_lo: *z.velocities.start(),
                    vel_hi: *z.velocities.end(),
                    root: z.root,
                    ..EditorZone::default()
                })
                .collect();
        }
        Some(snap)
    }
}

pub(super) fn saves(vars: &[crate::persist::Vars], slot: u8, id: i32) -> bool {
    vars.get(usize::from(slot))
        .map(|v| v.vars.as_slice())
        .unwrap_or_default()
        .iter()
        .any(|v| v.control == Some(id) && !v.instrument)
}
