//! Universal, format-agnostic scripting contract for `kontra-vm`.
//!
//! Provides a single orthogonal musical/structural verb set (`UniversalOp`)
//! and hexagonal `ScriptAdapter` port so every scripting frontend (bytecode
//! scripts, embedded Lua, native scripts, and declarative behavior scripts for
//! orchestral legato, drum hi-hat/bleed, or fretboard string engines) compiles
//! onto one runtime contract without adding vendor branches to `kontra-engine`.

use crate::{Action, HostApi, HostCall, HostValue, Text};

/// Capability flags declared by a `ScriptAdapter` frontend.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScriptCapabilities {
    pub coroutines: bool,
    pub per_note_expression: bool,
    pub dynamic_zones: bool,
    pub custom_ui: bool,
}

/// High-level, format-neutral musical & structural script operations.
#[derive(Debug, Clone, PartialEq)]
pub enum UniversalOp {
    /// Triggers a note on the engine (key, velocity, sample offset us, duration us).
    TriggerNote {
        key: u8,
        velocity: u8,
        offset_us: u32,
        duration_us: u32,
    },
    /// Releases an active note event by ID.
    ReleaseNote {
        event_id: i32,
    },
    /// Applies a per-note tuning/volume/pan change.
    SetNoteTuning {
        event_id: i32,
        millicents: i32,
    },
    SetNoteGain {
        event_id: i32,
        millidb: i32,
    },
    SetNotePan {
        event_id: i32,
        permille: i32,
    },
    /// Enables or disables a group (articulation switch, mic purge, round-robin gate).
    AllowGroup {
        group: i32,
        allow: bool,
    },
    /// Writes a normalized or integer engine parameter (`param`, `value`, `group`, `slot`, `generic`).
    SetEngineParam {
        param: i32,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    },
    /// Queries an engine parameter.
    GetEngineParam {
        param: i32,
        group: i32,
        slot: i32,
        generic: i32,
    },
    /// Chokes/fades an active event over `fade_us` microseconds (drum choke / string mute).
    FadeOut {
        event_id: i32,
        fade_us: u32,
        stop: bool,
    },
}

/// Executes a [`UniversalOp`] directly against any [`HostApi`] implementation,
/// translating high-level musical intent into the engine's canonical `HostCall`.
pub fn exec_universal(op: &UniversalOp, context: u64, host: &mut dyn HostApi) -> HostValue {
    let mut text_out = Text::EMPTY;
    macro_rules! dispatch {
        ($action:expr; $($arg:expr),+ $(,)?) => {
            host.call(HostCall {
                action: $action,
                context,
                ints: &[$(i64::from($arg)),+],
                texts: &[],
                cells: &mut [],
                text_cells: &mut [],
                text_out: &mut text_out,
            })
        };
    }
    match *op {
        UniversalOp::TriggerNote {
            key,
            velocity,
            offset_us,
            duration_us,
        } => {
            dispatch!(Action::PlayNote; key, velocity, offset_us, duration_us)
        }
        UniversalOp::ReleaseNote { event_id } => dispatch!(Action::NoteOff; event_id),
        UniversalOp::SetNoteTuning {
            event_id,
            millicents,
        } => {
            dispatch!(Action::ChangeTune; event_id, millicents, 0)
        }
        UniversalOp::SetNoteGain { event_id, millidb } => {
            dispatch!(Action::ChangeVol; event_id, millidb, 0)
        }
        UniversalOp::SetNotePan { event_id, permille } => {
            dispatch!(Action::ChangePan; event_id, permille, 0)
        }
        UniversalOp::AllowGroup { group, allow } => {
            dispatch!(if allow { Action::AllowGroup } else { Action::DisallowGroup }; group)
        }
        UniversalOp::SetEngineParam {
            param,
            value,
            group,
            slot,
            generic,
        } => {
            dispatch!(Action::SetEnginePar; param, value, group, slot, generic)
        }
        UniversalOp::GetEngineParam {
            param,
            group,
            slot,
            generic,
        } => {
            dispatch!(Action::GetEnginePar; param, group, slot, generic)
        }
        UniversalOp::FadeOut {
            event_id,
            fade_us,
            stop,
        } => {
            dispatch!(Action::FadeOut; event_id, fade_us, stop)
        }
    }
}

/// Hexagonal port for plugging any format's script compiler or declarative
/// behavior engine into `kontra-vm`.
pub trait ScriptAdapter: Send + Sync {
    /// Human-readable adapter identifier (e.g. `"native"`, `"legato"`, `"fretboard"`).
    fn language_id(&self) -> &'static str;

    /// Declares which runtime capabilities this adapter uses.
    fn capabilities(&self) -> ScriptCapabilities;

    /// Compiles source text into bytecode [`crate::Program`] or returns `(line, message)` diagnostics.
    ///
    /// # Errors
    /// Returns compiler diagnostics as `(1-based line, message)` pairs.
    fn compile(&self, source: &str) -> Result<crate::Program, Vec<(u32, String)>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RecordingHost {
        calls: Vec<(Action, Vec<i64>)>,
    }

    impl HostApi for RecordingHost {
        fn call(&mut self, call: HostCall<'_>) -> HostValue {
            self.calls.push((call.action, call.ints.to_vec()));
            HostValue::Int(42)
        }
    }

    #[test]
    fn universal_ops_translate_to_canonical_host_calls() {
        let mut host = RecordingHost { calls: Vec::new() };
        assert_eq!(
            exec_universal(
                &UniversalOp::TriggerNote {
                    key: 60,
                    velocity: 100,
                    offset_us: 250,
                    duration_us: 0,
                },
                7,
                &mut host
            ),
            HostValue::Int(42)
        );
        exec_universal(
            &UniversalOp::AllowGroup {
                group: 2,
                allow: false,
            },
            7,
            &mut host,
        );
        exec_universal(
            &UniversalOp::FadeOut {
                event_id: 9,
                fade_us: 5000,
                stop: true,
            },
            7,
            &mut host,
        );
        assert_eq!(host.calls.len(), 3);
        assert_eq!(
            host.calls.first(),
            Some(&(Action::PlayNote, vec![60, 100, 250, 0]))
        );
        assert_eq!(host.calls.get(1), Some(&(Action::DisallowGroup, vec![2])));
        assert_eq!(
            host.calls.get(2),
            Some(&(Action::FadeOut, vec![9, 5000, 1]))
        );
    }
}
