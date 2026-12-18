//! Piano-roll note names for loaded drum kits (CLAP `note-name`, VST3
//! `IKeyswitchController`). Derived at runtime from the instrument's own
//! script controls, never embedded library data.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use kontra_host::rack::Rack;
use kontra_ui_model::Value;
use moose::core::main_thread::{
    HostNotice, HostNotifier, Keyswitch, KeyswitchKind, MainThreadHooks, NoteName,
};
use moose::core::thread::MainThread;

type Names = Vec<(u8, String)>;

#[derive(Default)]
struct State {
    names: Names,
    notifier: Option<HostNotifier>,
    /// `(part generation, view revision, editor revision)` whose mapping was last read.
    signature: Option<(u64, u64, u64)>,
    /// Parsed label tables cached per part generation and editor revision.
    labels_generation: Option<(u64, u64)>,
    labels: BTreeMap<usize, String>,
}

/// Shared between the audio/control-side tick (writer) and the host's
/// main-thread hooks (readers + notifier).
#[derive(Clone, Default)]
pub(crate) struct Channel(Arc<Mutex<State>>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Channel {
    fn names(&self) -> Names {
        lock(&self.0).names.clone()
    }
}

/// The plugin's host-thread hooks.
pub struct Hooks {
    channel: Channel,
}

impl Hooks {
    pub(crate) fn new(channel: Channel) -> Self {
        Self { channel }
    }
}

impl MainThreadHooks for Hooks {
    fn connect(&mut self, notifier: HostNotifier) {
        let names = {
            let mut state = lock(&self.channel.0);
            state.notifier = Some(notifier.clone());
            !state.names.is_empty()
        };
        if names {
            notifier.notify(HostNotice::NOTE_NAMES | HostNotice::KEYSWITCHES);
        }
    }

    fn note_names(&self, _cx: &MainThread) -> Vec<NoteName> {
        self.channel
            .names()
            .into_iter()
            .map(|(key, name)| NoteName {
                name,
                port: None,
                key: Some(key),
                channel: None,
            })
            .collect()
    }

    fn keyswitches(&self, _cx: &MainThread, bus: u32, _channel: u8) -> Vec<Keyswitch> {
        if bus != 0 {
            return Vec::new();
        }
        self.channel
            .names()
            .into_iter()
            .map(|(key, name)| Keyswitch {
                kind: KeyswitchKind::NoteOn,
                short_title: name.clone(),
                title: name,
                min_key: key,
                max_key: key,
                remapped_key: -1,
                unit_id: 0,
            })
            .collect()
    }
}

/// Re-reads the loaded kit's MIDI map after a control tick and tells the host
/// when it changed. Only a single loaded part reports names: a multi-part
/// KONTRA rack has no one piano-roll map.
pub(crate) fn refresh(channel: &Channel, rack: &Rack) {
    let mut parts = rack.parts().iter().flatten();
    let (Some(part), None) = (parts.next(), parts.next()) else {
        clear(channel);
        return;
    };
    let Some(view) = part.view.as_ref() else {
        clear(channel);
        return;
    };
    let tree = view.tree();
    let generation = part.script.generation();
    let editor_revision = part.editor_state.revision;
    let signature = (generation, view.revision, editor_revision);

    let labels_needed = {
        let state = lock(&channel.0);
        if state.signature == Some(signature) {
            return;
        }
        state.labels_generation != Some((generation, editor_revision))
    };
    let fresh_labels = labels_needed.then(|| {
        let mut labels = BTreeMap::new();
        for source in &part.editor_state.script_sources {
            for array in [
                "!ART__Text[",
                "%ART__Text[",
                "!ArticulationNames[",
                "%ArticulationNames[",
            ] {
                parse_labels(source, array, &mut labels);
            }
        }
        labels
    });

    let mut state = lock(&channel.0);
    if state.signature == Some(signature) {
        return;
    }
    state.signature = Some(signature);
    if let Some(labels) = fresh_labels {
        state.labels = labels;
        state.labels_generation = Some((generation, editor_revision));
    }

    let mut by_key: BTreeMap<u8, String> = BTreeMap::new();
    let mut mapped: Vec<(u8, bool, usize, String)> = Vec::new();
    for widget in &tree.widgets {
        let Some((index, alt)) = control_index(&widget.name) else {
            continue;
        };
        let Some(Value::Integer(value)) = widget.value.as_ref() else {
            continue;
        };
        let Ok(key) = u8::try_from(*value) else {
            continue;
        };
        let Some(label) = state.labels.get(&index) else {
            continue;
        };
        let name = if alt {
            format!("{label} (alt)")
        } else {
            label.clone()
        };
        mapped.push((key, alt, index, name));
    }
    // Prefer the primary articulation when two controls claim one key.
    mapped.sort_by_key(|&(key, alt, index, _)| (key, alt, index));
    for (key, _alt, _index, name) in mapped {
        by_key.entry(key).or_insert(name);
    }
    let names: Names = by_key.into_iter().collect();
    if state.names == names {
        return;
    }
    state.names = names;
    let notifier = state.notifier.clone();
    drop(state);
    if let Some(notifier) = notifier {
        notifier.notify(HostNotice::NOTE_NAMES | HostNotice::KEYSWITCHES);
    }
}

fn clear(channel: &Channel) {
    let mut state = lock(&channel.0);
    state.signature = None;
    if state.names.is_empty() {
        return;
    }
    state.names.clear();
    let notifier = state.notifier.clone();
    drop(state);
    if let Some(notifier) = notifier {
        notifier.notify(HostNotice::NOTE_NAMES | HostNotice::KEYSWITCHES);
    }
}

fn parse_labels(source: &str, needle: &str, out: &mut BTreeMap<usize, String>) {
    let mut rest = source;
    while let Some(at) = rest.find(needle) {
        let after = &rest[at + needle.len()..];
        let Some(end) = after.find(']') else {
            break;
        };
        let Ok(index) = after[..end].trim().parse::<usize>() else {
            rest = &after[end + 1..];
            continue;
        };
        let after = after[end + 1..].trim_start();
        let Some(after) = after.strip_prefix(":=") else {
            rest = after;
            continue;
        };
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('"') else {
            rest = after;
            continue;
        };
        let Some(close) = after.find('"') else {
            break;
        };
        if let Some(label) = after.get(..close) {
            let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
            if !label.is_empty() {
                out.insert(index, label);
            }
        }
        rest = &after[close + 1..];
    }
}

/// `$ART__note_7` / `$ART__note_alt_7`, or Modern & Massive's `$OPT_Note7` /
/// `$OPT_NoteAlt7`.
fn control_index(name: &str) -> Option<(usize, bool)> {
    if let Some(rest) = name.strip_prefix("$ART__note_alt_") {
        return rest.parse::<usize>().ok().map(|n| (n, true));
    }
    if let Some(rest) = name.strip_prefix("$ART__note_") {
        return rest.parse::<usize>().ok().map(|n| (n, false));
    }
    if let Some(rest) = name.strip_prefix("$OPT_NoteAlt") {
        return rest.parse::<usize>().ok().map(|n| (n, true));
    }
    if let Some(rest) = name.strip_prefix("$OPT_Note") {
        return rest.parse::<usize>().ok().map(|n| (n, false));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ggd_label_arrays_and_control_names() {
        let okw = r#"
            !ART__Text[1] := "Kick"
            !ART__Text[2] := "Snare - Hit"
        "#;
        let mut labels = BTreeMap::new();
        parse_labels(okw, "!ART__Text[", &mut labels);
        assert_eq!(labels.get(&1).map(String::as_str), Some("Kick"));
        assert_eq!(labels.get(&2).map(String::as_str), Some("Snare - Hit"));

        let modern = r#"
            !ArticulationNames[3] := "Snare -  Hit"
            !ArticulationNames[19] := "Ride - Bell"
        "#;
        let mut labels = BTreeMap::new();
        parse_labels(modern, "!ArticulationNames[", &mut labels);
        assert_eq!(labels.get(&3).map(String::as_str), Some("Snare - Hit"));
        assert_eq!(labels.get(&19).map(String::as_str), Some("Ride - Bell"));

        assert_eq!(control_index("$ART__note_1"), Some((1, false)));
        assert_eq!(control_index("$ART__note_alt_1"), Some((1, true)));
        assert_eq!(control_index("$OPT_Note19"), Some((19, false)));
        assert_eq!(control_index("$OPT_NoteAlt8"), Some((8, true)));
        assert_eq!(control_index("$ART__voloffset_1"), None);
    }
}
