//! Host-side unified Editor Mode engine: invertible undo/redo history with
//! gesture coalescing, A/B original-vs-edited compare, `UserOverrideMask`
//! preventing script clobbering, single-in-flight `SwapGate` for RT-safe
//! `Plan` swaps, and batch filename auto-mapping.

use std::collections::HashSet;

use kontra_engine::edit::EditFrame;
use kontra_protocol::edit::{DeltaPatch, EditOp, EditScope};

/// One undoable transaction (potentially coalesced across a continuous drag).
#[derive(Debug, Clone, PartialEq)]
pub struct EditTx {
    pub tx_id: u64,
    pub label: &'static str,
    pub forward: EditOp,
    pub inverse: EditOp,
}

/// Invertible undo/redo history with `tx_id` gesture coalescing and A/B compare.
#[derive(Debug, Default, Clone)]
pub struct EditHistory {
    undo: Vec<EditTx>,
    redo: Vec<EditTx>,
    ab_original: bool,
}

impl EditHistory {
    /// Records an applied edit. If `tx_id != 0` matches the top undo entry, the
    /// forward op is updated in place while preserving the original `inverse`
    /// so a 120-frame knob drag collapses into one undo step.
    pub fn push(&mut self, tx_id: u64, forward: EditOp, inverse: EditOp) {
        self.ab_original = false;
        self.redo.clear();
        if tx_id != 0
            && let Some(top) = self.undo.last_mut()
            && top.tx_id == tx_id
        {
            top.label = forward.label();
            top.forward = forward;
            return;
        }
        self.undo.push(EditTx {
            tx_id,
            label: forward.label(),
            forward,
            inverse,
        });
    }

    /// Pops the latest transaction and returns its inverse op to apply.
    pub fn undo(&mut self) -> Option<EditOp> {
        let tx = self.undo.pop()?;
        let op = tx.inverse.clone();
        self.redo.push(tx);
        self.ab_original = false;
        Some(op)
    }

    /// Re-applies the latest undone transaction and returns its forward op.
    pub fn redo(&mut self) -> Option<EditOp> {
        let tx = self.redo.pop()?;
        let op = tx.forward.clone();
        self.undo.push(tx);
        self.ab_original = false;
        Some(op)
    }

    /// Toggles A/B comparison between Original (unmodified library) and Edited.
    pub fn toggle_ab(&mut self) -> bool {
        self.ab_original = !self.ab_original;
        self.ab_original
    }

    #[must_use]
    pub const fn is_ab_original(&self) -> bool {
        self.ab_original
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    #[must_use]
    pub fn undo_label(&self) -> &str {
        self.undo.last().map_or("", |t| t.label)
    }

    #[must_use]
    pub fn redo_label(&self) -> &str {
        self.redo.last().map_or("", |t| t.label)
    }

    #[must_use]
    pub fn delta_count(&self) -> usize {
        self.undo.len()
    }

    /// Returns the active edit ops (empty while A/B is toggled to Original).
    pub fn active_ops(&self) -> Vec<EditOp> {
        if self.ab_original {
            Vec::new()
        } else {
            self.undo.iter().map(|t| t.forward.clone()).collect()
        }
    }

    /// Exports the current edit stack as a non-destructive `.kontra.delta` overlay.
    #[must_use]
    pub fn to_delta_patch(
        &self,
        base_path: impl Into<String>,
        base_hash: impl Into<String>,
    ) -> DeltaPatch {
        DeltaPatch::new(
            base_path,
            base_hash,
            self.undo.iter().map(|t| t.forward.clone()).collect(),
        )
    }
}

/// Arbitrates user Editor Mode edits vs live KSP/Lua script mutations so
/// scripts cannot silently clobber parameters the user explicitly pinned.
#[derive(Debug, Default, Clone)]
pub struct UserOverrideMask {
    pinned: HashSet<(EditScope, u16)>,
}

impl UserOverrideMask {
    pub fn pin(&mut self, scope: EditScope, param: u16) {
        self.pinned.insert((scope, param));
    }

    pub fn unpin(&mut self, scope: EditScope, param: u16) {
        self.pinned.remove(&(scope, param));
    }

    #[must_use]
    pub fn is_pinned(&self, scope: EditScope, param: u16) -> bool {
        self.pinned.contains(&(scope, param))
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.pinned.len()
    }
}

/// Enforces at most one in-flight structural `ZoneSwap` per part so rapid
/// structural edits or undo/redo bursts coalesce on the control thread and the
/// audio thread never drops the last `Arc<Plan>`.
#[derive(Debug, Default, Clone)]
pub struct SwapGate {
    in_flight: bool,
    dirty_pending: bool,
    revision: u64,
}

impl SwapGate {
    /// Requests a structural swap. Returns `Some(rev)` if it can be dispatched
    /// immediately, or `None` if coalesced behind an in-flight swap.
    pub fn request(&mut self) -> Option<u64> {
        if self.in_flight {
            self.dirty_pending = true;
            None
        } else {
            self.in_flight = true;
            self.dirty_pending = false;
            self.revision = self.revision.saturating_add(1);
            Some(self.revision)
        }
    }

    /// Marks the in-flight swap retired on the control thread. Returns
    /// `Some(next_rev)` if a coalesced follow-up swap should now be dispatched.
    pub fn complete(&mut self) -> Option<u64> {
        self.in_flight = false;
        if self.dirty_pending {
            self.dirty_pending = false;
            self.in_flight = true;
            self.revision = self.revision.saturating_add(1);
            Some(self.revision)
        } else {
            None
        }
    }

    #[must_use]
    pub const fn is_in_flight(&self) -> bool {
        self.in_flight
    }
}

/// One auto-mapped zone derived from a sample filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoMappedZone {
    pub path: String,
    pub root: u8,
    pub key_lo: u8,
    pub key_hi: u8,
    pub vel_lo: u8,
    pub vel_hi: u8,
    pub rr_group: u8,
}

/// Parses pitch (`C#3`, `F2`, `Bb4`), velocity (`v064`, `vel100`), and
/// round-robin (`rr2`) tokens from sample filenames and fills key gaps cleanly.
#[must_use]
pub fn auto_map_filenames(paths: &[String]) -> Vec<AutoMappedZone> {
    let mut zones: Vec<AutoMappedZone> = paths
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            let stem = path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(path)
                .rsplit_once('.')
                .map_or(path.as_str(), |(s, _)| s);
            let root = parse_note_token(stem)
                .unwrap_or_else(|| u8::try_from(48 + (idx % 48)).unwrap_or(60));
            let vel = parse_velocity_token(stem);
            let rr = parse_rr_token(stem).unwrap_or(1);
            AutoMappedZone {
                path: path.clone(),
                root,
                key_lo: root,
                key_hi: root,
                vel_lo: vel.map_or(1, |v| v.saturating_sub(15).max(1)),
                vel_hi: vel.unwrap_or(127),
                rr_group: rr,
            }
        })
        .collect();

    // Sort by (rr_group, root) and fill key gaps between adjacent roots in the same RR layer.
    zones.sort_by_key(|z| (z.rr_group, z.root, z.vel_hi));
    let len = zones.len();
    for i in 0..len {
        let Some(cur) = zones.get(i).cloned() else {
            continue;
        };
        if let Some(next) = zones.get(i + 1)
            && next.rr_group == cur.rr_group
            && next.root > cur.root
        {
            let mid = cur.root + (next.root - cur.root) / 2;
            if let Some(c) = zones.get_mut(i) {
                c.key_hi = mid;
            }
            if let Some(n) = zones.get_mut(i + 1) {
                n.key_lo = mid.saturating_add(1).min(n.root);
            }
        }
    }
    zones
}

fn parse_note_token(stem: &str) -> Option<u8> {
    for tok in stem.split(['_', '-', ' ']) {
        let bytes = tok.as_bytes();
        let Some(&letter) = bytes.first() else {
            continue;
        };
        let base: i16 = match letter.to_ascii_uppercase() {
            b'C' => 0,
            b'D' => 2,
            b'E' => 4,
            b'F' => 5,
            b'G' => 7,
            b'A' => 9,
            b'B' => 11,
            _ => continue,
        };
        let (semi, rest) = match bytes.get(1) {
            Some(b'#') | Some(b's') | Some(b'S') => (1i16, bytes.get(2..)?),
            Some(b'b') => (-1i16, bytes.get(2..)?),
            _ => (0i16, bytes.get(1..)?),
        };
        let oct_str = std::str::from_utf8(rest).ok()?;
        let Ok(octave) = oct_str.parse::<i16>() else {
            continue;
        };
        if (-1..=9).contains(&octave) {
            let midi = (octave + 1) * 12 + base + semi;
            if (0..=127).contains(&midi) {
                return u8::try_from(midi).ok();
            }
        }
    }
    None
}

fn parse_velocity_token(stem: &str) -> Option<u8> {
    for tok in stem.split(['_', '-', ' ']) {
        let lower = tok.to_ascii_lowercase();
        let digits = lower
            .strip_prefix("vel")
            .or_else(|| lower.strip_prefix('v'));
        if let Some(d) = digits
            && let Ok(v) = d.parse::<u8>()
            && (1..=127).contains(&v)
        {
            return Some(v);
        }
    }
    None
}

fn parse_rr_token(stem: &str) -> Option<u8> {
    for tok in stem.split(['_', '-', ' ']) {
        let lower = tok.to_ascii_lowercase();
        if let Some(d) = lower.strip_prefix("rr")
            && let Ok(r) = d.parse::<u8>()
            && r > 0
        {
            return Some(r);
        }
    }
    None
}

/// Per-part live Editor Mode session combining `EditHistory`, `UserOverrideMask`,
/// `SwapGate`, group solo/mute arbitration, script source/diagnostic buffers,
/// and `.kontra.delta` serialization.
#[derive(Debug, Clone)]
pub struct PartEditorState {
    pub base_path: String,
    pub base_hash: String,
    pub format_tag: String,
    pub history: EditHistory,
    pub overrides: UserOverrideMask,
    pub swap_gate: SwapGate,
    pub group_mutes: Vec<bool>,
    pub group_solos: Vec<bool>,
    pub mpe_curve: [f32; 5],
    pub script_names: Vec<String>,
    pub script_languages: Vec<String>,
    pub script_sources: Vec<String>,
    pub script_diagnostics: Vec<Vec<(u32, String)>>,
    pub revision: u64,
    /// Latest live engine readback frame returned from the audio thread.
    pub edit_frame: Option<Box<EditFrame>>,
    /// Spare pre-allocated readback frame waiting to be sent to audio thread.
    pub edit_spare: Option<Box<EditFrame>>,
    /// Highest audio `ui_epoch` captured in `edit_frame`.
    pub edit_epoch_seen: u64,
    /// Set when an edit landed and a fresh readback should be requested.
    pub edit_dirty: bool,
    /// Sound-tab envelope & filter/EQ edits recorded for session persistence.
    pub sound_edits: Vec<crate::state::SavedSoundEdit>,
    /// Touched direct-bound face controls (`Binding::Param` / `Cc` / `Macro`) for session persistence.
    pub direct_controls: Vec<crate::state::SavedDirectControl>,
}

impl Default for PartEditorState {
    fn default() -> Self {
        Self {
            base_path: String::new(),
            base_hash: String::new(),
            format_tag: String::new(),
            history: EditHistory::default(),
            overrides: UserOverrideMask::default(),
            swap_gate: SwapGate::default(),
            group_mutes: Vec::new(),
            group_solos: Vec::new(),
            mpe_curve: [0.0, 0.25, 0.5, 0.75, 1.0],
            script_names: Vec::new(),
            script_languages: Vec::new(),
            script_sources: Vec::new(),
            script_diagnostics: Vec::new(),
            revision: 0,
            edit_frame: None,
            edit_spare: None,
            edit_epoch_seen: 0,
            edit_dirty: false,
            sound_edits: Vec::new(),
            direct_controls: Vec::new(),
        }
    }
}

impl PartEditorState {
    /// Records and coalesces a Sound-tab edit by `(group, param)`, always
    /// moving the newest edit to the back so mixed `Some(g)` / `None` replay
    /// preserves exact chronological precedence.
    pub fn record_sound_edit(
        &mut self,
        group: Option<usize>,
        param: crate::sound::Param,
        value: f64,
    ) {
        if !value.is_finite() {
            return;
        }
        self.sound_edits
            .retain(|e| !(e.param == param && (group.is_none() || e.group == group)));
        self.sound_edits.push(crate::state::SavedSoundEdit {
            group,
            param,
            value,
        });
    }

    /// Removes earlier Sound-tab envelope edits superseded by an Editor Mode
    /// `SetGroupEnvelope` on `group`.
    pub fn clear_group_envelope_sound_edits(&mut self, group: usize) {
        use crate::sound::Param as P;
        self.sound_edits.retain(|e| {
            let is_env = matches!(
                e.param,
                P::Attack | P::Hold | P::Decay | P::Sustain | P::Release
            );
            !(is_env && e.group == Some(group))
        });
    }

    /// Clears persisted per-part edits when a preset recall/restart replaces the part.
    pub fn clear_for_recall(&mut self) {
        self.sound_edits.clear();
        self.direct_controls.clear();
        self.history = EditHistory::default();
    }

    /// Records and coalesces a direct-bound face widget edit (`Binding::Param` / `Cc` / `Macro`).
    pub fn record_direct_control(&mut self, widget: String, index: usize, value: f64) {
        if !value.is_finite() {
            return;
        }
        if !widget.is_empty() {
            self.direct_controls.retain(|c| c.widget != widget);
        } else {
            self.direct_controls
                .retain(|c| !(c.widget.is_empty() && c.index == index));
        }
        self.direct_controls.push(crate::state::SavedDirectControl {
            widget,
            index,
            value,
        });
    }
    /// Initializes group/script metadata when a part loads.
    pub fn init_for_load(
        &mut self,
        format_tag: String,
        group_count: usize,
        scripts: Vec<(String, String, String)>,
    ) {
        self.format_tag = format_tag;
        self.group_mutes = vec![false; group_count];
        self.group_solos = vec![false; group_count];
        self.script_names.clear();
        self.script_languages.clear();
        self.script_sources.clear();
        self.script_diagnostics.clear();
        for (name, lang, src) in scripts {
            self.script_names.push(name);
            self.script_languages.push(lang);
            self.script_sources.push(src);
            self.script_diagnostics.push(Vec::new());
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Computes effective mute for group `g` (`muted || (any_solo && !solo)`).
    #[must_use]
    pub fn effective_group_mute(&self, g: usize) -> bool {
        let any_solo = self.group_solos.iter().any(|&s| s);
        let muted = self.group_mutes.get(g).copied().unwrap_or(false);
        let solo = self.group_solos.get(g).copied().unwrap_or(false);
        muted || (any_solo && !solo)
    }

    /// Applies an edit operation, recording its inverse in `EditHistory`,
    /// updating `UserOverrideMask` for pin ops, and returning `(is_rt_lane, swap_rev)`.
    pub fn apply(&mut self, tx_id: u64, forward: EditOp, inverse: EditOp) -> (bool, Option<u64>) {
        if let EditOp::PinOverride {
            scope,
            param,
            pinned,
        } = forward
        {
            if pinned {
                self.overrides.pin(scope, param);
            } else {
                self.overrides.unpin(scope, param);
            }
        }
        let rt = forward.is_rt_param_lane();
        self.history.push(tx_id, forward, inverse);
        self.revision = self.revision.wrapping_add(1);
        let rev = if rt { None } else { self.swap_gate.request() };
        (rt, rev)
    }

    /// Exports the current session as a `.kontra.delta` TOML string.
    ///
    /// # Errors
    /// Returns a TOML serialization error if encoding fails.
    pub fn save_delta_toml(&self) -> Result<String, String> {
        self.history
            .to_delta_patch(&self.base_path, &self.base_hash)
            .to_toml()
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_history_coalesces_drags_and_supports_undo_redo_and_ab() {
        let mut h = EditHistory::default();
        let inv = EditOp::SetModRouteDepth {
            group: 0,
            route: 0,
            depth: 0.2,
        };
        h.push(
            42,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.5,
            },
            inv.clone(),
        );
        h.push(
            42,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.85,
            },
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.5,
            },
        );
        assert_eq!(h.delta_count(), 1);
        assert!(!h.is_ab_original());
        assert!(h.toggle_ab());
        assert!(h.active_ops().is_empty());
        assert!(!h.toggle_ab());
        assert_eq!(h.active_ops().len(), 1);

        let undone = h.undo().expect("undo op");
        assert_eq!(undone, inv);
        assert!(h.can_redo());
        let redone = h.redo().expect("redo op");
        assert_eq!(
            redone,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.85
            }
        );
    }

    #[test]
    fn swap_gate_coalesces_bursts_to_single_in_flight() {
        let mut gate = SwapGate::default();
        assert_eq!(gate.request(), Some(1));
        assert_eq!(gate.request(), None);
        assert_eq!(gate.request(), None);
        assert_eq!(gate.complete(), Some(2));
        assert_eq!(gate.complete(), None);
        assert!(!gate.is_in_flight());
    }

    #[test]
    fn auto_map_parses_notes_velocity_rr_and_fills_gaps() {
        let files = vec![
            "violin_C3_v064_rr1.wav".to_owned(),
            "violin_G3_v100_rr1.wav".to_owned(),
            "violin_C3_v064_rr2.wav".to_owned(),
        ];
        let mapped = auto_map_filenames(&files);
        assert_eq!(mapped.len(), 3);
        let first = mapped.first().expect("first");
        let second = mapped.get(1).expect("second");
        let third = mapped.get(2).expect("third");
        assert_eq!(first.root, 48); // C3
        assert_eq!(second.root, 55); // G3
        assert_eq!(first.key_hi, 51); // midpoint gap fill
        assert_eq!(second.key_lo, 52);
        assert_eq!(third.rr_group, 2);
    }

    #[test]
    fn user_override_mask_tracks_pinned_params() {
        let mut mask = UserOverrideMask::default();
        let scope = EditScope::Group { part: 0, group: 2 };
        assert!(!mask.is_pinned(scope, 7));
        mask.pin(scope, 7);
        assert!(mask.is_pinned(scope, 7));
        assert_eq!(mask.count(), 1);
        mask.unpin(scope, 7);
        assert_eq!(mask.count(), 0);
    }

    #[test]
    fn part_editor_state_coordinates_lanes_pins_and_delta() {
        let mut st = PartEditorState {
            base_path: "strings.nki".to_owned(),
            base_hash: "sha256:0011".to_owned(),
            ..PartEditorState::default()
        };
        let scope = EditScope::Group { part: 0, group: 0 };
        let (rt1, rev1) = st.apply(
            1,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.75,
            },
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.25,
            },
        );
        assert!(rt1 && rev1.is_none());
        let (rt2, rev2) = st.apply(
            0,
            EditOp::PinOverride {
                scope,
                param: 3,
                pinned: true,
            },
            EditOp::PinOverride {
                scope,
                param: 3,
                pinned: false,
            },
        );
        assert!(!rt2 && rev2 == Some(1));
        assert!(st.overrides.is_pinned(scope, 3));
        let toml = st.save_delta_toml().expect("delta toml");
        let parsed = DeltaPatch::from_toml(&toml).expect("parse delta");
        assert_eq!(parsed.ops.len(), 2);
    }
}
