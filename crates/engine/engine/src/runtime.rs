//! Script actions that read live MIDI state, runtime counters, group
//! selection, zones and host stubs — out of `script.rs` so it stays readable.

use kontra_vm::{Action, HostCall, HostValue, Text};

use crate::Engine;
use crate::queue::Exit;
use crate::script::{Kind, host_dispatch, text_val};

/// Standard Kontakt 12-semitone musical scales (`get_scale`, `get_scale_name`):
/// `(long_name, short_name, bitmask)` where bit `i` = semitone `i` above root.
const SCALES: &[(&str, &str, u16)] = &[
    ("Chromatic", "Chrom", 0xFFF),
    ("Major", "Maj", 0xAB5),
    ("Minor", "Min", 0x5AD),
    ("Dorian", "Dor", 0x6AD),
    ("Phrygian", "Phryg", 0x5AB),
    ("Lydian", "Lyd", 0xAD5),
    ("Mixolydian", "Mixo", 0x6B5),
    ("Locrian", "Locr", 0x56B),
    ("Harmonic Minor", "Harm Min", 0x9AD),
    ("Melodic Minor", "Mel Min", 0xAAD),
    ("Major Pentatonic", "Maj Pent", 0x295),
    ("Minor Pentatonic", "Min Pent", 0x4A9),
    ("Blues", "Blues", 0x4E9),
    ("Whole Tone", "Whole", 0x555),
    ("Diminished", "Dim", 0xB6D),
    ("Augmented", "Aug", 0x999),
    ("Harmonic Major", "Harm Maj", 0x9B5),
    ("Phrygian Dominant", "Phryg Dom", 0x5B3),
    ("Double Harmonic", "Dbl Harm", 0x9B3),
    ("Hirajoshi", "Hira", 0x1A5),
];

/// Rotates a 12-bit pitch-class scale mask up by `key` semitones (`0..12`).
pub(crate) fn rotate_scale_bits(bits: u16, key: u8) -> u16 {
    let shift = u32::from(key % 12);
    if shift == 0 {
        bits & 0xFFF
    } else {
        (((u32::from(bits) << shift) | (u32::from(bits) >> (12 - shift))) & 0xFFF) as u16
    }
}

/// The performance-view name a script asks for, without its `.nckp` suffix.
/// Scripts pass either the stem or the file name (`load_performance_view`).
fn performance_view_stem(name: &str) -> &str {
    let name = name.trim();
    if name.len() >= 5
        && name.is_char_boundary(name.len() - 5)
        && name[name.len() - 5..].eq_ignore_ascii_case(".nckp")
    {
        &name[..name.len() - 5]
    } else {
        name
    }
}

/// Returns the 12-bit scale bitmask for scale index `idx` (falling back to index 0).
pub(crate) fn scale_bits(idx: usize) -> u16 {
    SCALES
        .get(idx)
        .or_else(|| SCALES.first())
        .map_or(0xFFF, |&(_, _, b)| b)
}

impl Engine {
    /// Answers `call` when it is one of these; `None` for the rest.
    pub(crate) fn runtime_call(&mut self, call: &mut HostCall<'_>) -> Option<HostValue> {
        let int = |i: usize| call.ints.get(i).map_or(0, |&v| v as i32);
        host_dispatch!(opt call.action, {
            Action::PolyAt => usize::try_from(int(0))
                .ok()
                .and_then(|k| self.poly_at.get(k))
                .copied()
                .unwrap_or(0),
            Action::NcNum => self.running.note_controller().map_or(0, |(cc, _, _)| i32::from(cc)),
            Action::NcNote => self.running.note_controller().map_or(0, |(_, n, _)| n),
            Action::NcValue => self.running.note_controller().map_or(0, |(_, _, v)| v),
            Action::MidiCommand => self.running.midi()[0],
            Action::MidiByte1 => self.running.midi()[2],
            Action::MidiByte2 => self.running.midi()[3],
            Action::PolyAtNum => if self.running.is(Kind::PolyAt) { self.running.controller() } else { 0 },
            Action::KspTimer => {
                (self.now.0.saturating_sub(self.timer_at.0) * 1_000_000 / u64::from(self.rate)) as i32
            },
            Action::ResetKspTimer => self.timer_at = self.now,
            Action::GroupsSelected => self.is_group_selected(int(0)),
            Action::NumGroupsSelected => self.groups.len() as i32,
            Action::GetEventIds => {
                let (base, len) = (usize::try_from(int(0)).unwrap_or(usize::MAX), usize::try_from(int(1)).unwrap_or(0));
                let cells = call.cells.get_mut(base..).unwrap_or_default();
                let ids = self
                    .notes
                    .live()
                    .filter(|(_, n)| !n.ignored)
                    .map(|(r, _)| i64::from(r.event_id()));
                for (cell, id) in cells.iter_mut().take(len).zip(ids.chain(std::iter::repeat(0))) {
                    *cell = id;
                }
            },
            Action::SetNksNavName => self.extras.nks_nav.set_name(
                int(0),
                int(1),
                call.texts.first().map_or("", Text::as_str),
            ),
            Action::SetNksNavPar => self.extras.nks_nav.set_par(int(0), int(1), int(2)),
            Action::ResetNksNav => self.extras.nks_nav.reset(),
            Action::LoadKompleteUi => self
                .extras
                .request_komplete_ui(call.texts.first().map_or("", Text::as_str)),
            Action::LoadNativeUi => self
                .extras
                .request_native_ui(call.texts.first().map_or("", Text::as_str)),
            Action::SetUiWfProperty | Action::AttachZone => (),
            Action::ExposeControls => self.extras.exposed_controls = true,
            Action::HideInstIcon => self.extras.inst_icon_hidden = true,
            Action::SetMapEditorEventColor => self.extras.map_editor_event_color = int(0),
            Action::ShowLibraryTab => self.extras.library_tab_requested = true,
            Action::WillNeverTerminate => {
                if let Some(co) = self.running_co {
                    self.extras.mark_non_terminating(co.raw());
                }
            },
            Action::DontUseMachineMode => {
                let target = crate::NoteRef::from_event_id(int(0)).or_else(|| self.running.event());
                if let Some(nr) = target {
                    self.extras.mark_no_machine_event(nr.event_id());
                    for s in self
                        .voices
                        .iter_mut()
                        .filter(|s| s.note == Some(nr) && s.voice.is_active())
                    {
                        s.voice.configure_source_mode(None);
                        s.voice.set_source_hook(None);
                    }
                }
            },
            Action::WatchVar => {
                self.extras
                    .push_watch(self.running.slot, int(0), call.ints.get(1).copied().unwrap_or(0));
            },
            Action::WatchArrayIdx => {
                let (base, len, idx) = (int(0), int(1), int(2));
                let val = usize::try_from(base)
                    .ok()
                    .zip(usize::try_from(idx).ok())
                    .filter(|&(_, i)| i < usize::try_from(len).unwrap_or(0))
                    .and_then(|(b, i)| call.cells.get(b + i).copied())
                    .unwrap_or(0);
                self.extras.push_watch(self.running.slot, idx, val);
            },
            Action::InstPerfviewId => (0..self.plan.scripts.len())
                .find(|&s| self.ui.page(s as u8).is_some_and(|p| p.performance))
                .map_or(0, |s| (s as i32) + 1),
            Action::AsyncStrValue => text_val(
                call.text_out,
                Text::from_str_cut(self.extras.async_str_value.as_str()).0,
            ),
            Action::Db3DatabaseDir | Action::SqlitePath => {
                let mut out = self
                    .script()
                    .and_then(|s| s.library_folder.or(s.factory_folder))
                    .unwrap_or(Text::EMPTY);
                if !out.as_str().is_empty() && !out.as_str().ends_with(['/', '\\']) {
                    let _ = out.push("/");
                }
                let _ = out.push(if call.action == Action::Db3DatabaseDir {
                    "db3"
                } else {
                    "komplete.db3"
                });
                text_val(call.text_out, out)
            },
            Action::RootPanel => 0i32,
            Action::LoadPerformanceView => {
                let asked = call.texts.first().map_or("", Text::as_str);
                let prepared = self.script().and_then(|s| s.view.as_deref());
                if !prepared.is_some_and(|v| {
                    v.eq_ignore_ascii_case(performance_view_stem(asked))
                }) {
                    self.count_unhandled(Action::LoadPerformanceView);
                }
            },
            Action::FindZone => {
                let name = call.texts.first().map_or("", Text::as_str);
                self.plan.find_zone(name).map_or(-1, |id| i32::try_from(id).unwrap_or(-1))
            },
            Action::GetZonePar => {
                let id = u32::try_from(int(0)).ok();
                match (id, self.engine_par(int(1))) {
                    (Some(id), Some(crate::EnginePar::Zone(par))) => self.plan.zone_par(id, par).unwrap_or(-1),
                    (Some(id), _) if self.plan.zone_group(id).is_some() => {
                        self.count_unhandled(Action::GetZonePar);
                        0
                    }
                    _ => -1,
                }
            },
            Action::SetZonePar => match (u32::try_from(int(0)), self.engine_par(int(1))) {
                (Ok(zone), Some(crate::EnginePar::Zone(par))) => self.set_zone_par(zone, par, int(2)),
                _ => return None,
            },
            Action::SetVoiceLimit => {
                let idx = usize::from(int(0) == kontra_vm::midi::VL_HQ);
                if let Some(limit) = self.voice_limits.get_mut(idx) {
                    *limit = int(1).max(1);
                }
                if let Some(active) = self.voice_limit_set.get_mut(idx) {
                    *active = true;
                }
                self.start_async(Exit::Done)
            },
            Action::GetVoiceLimit => self
                .voice_limits
                .get(usize::from(int(0) == kontra_vm::midi::VL_HQ))
                .copied()
                .unwrap_or(0),
            Action::FsNavigate => self.navigate(self.running.slot, int(0), int(1)),
            Action::FsGetFilename => text_val(call.text_out, Text::EMPTY),
            Action::GetScale => {
                let (raw_idx, base, len) = (
                    int(0),
                    usize::try_from(int(1)).unwrap_or(usize::MAX),
                    usize::try_from(int(2)).unwrap_or(0),
                );
                let bits = if raw_idx < 0 {
                    self.active_global_scale_bits()
                } else {
                    scale_bits(raw_idx as usize)
                };
                let cells = call.cells.get_mut(base..).unwrap_or_default();
                for (i, dst) in cells.iter_mut().take(len.min(12)).enumerate() {
                    *dst = i64::from((bits >> i) & 1);
                }
            },
            Action::GetScaleName => {
                let raw_idx = int(0);
                let idx = if raw_idx < 0 {
                    usize::try_from(self.global_scale).ok()
                } else {
                    usize::try_from(raw_idx).ok()
                };
                let short = int(1) != 0;
                let name = idx
                    .and_then(|i| SCALES.get(i))
                    .map_or("", |&(long_n, short_n, _)| if short { short_n } else { long_n });
                text_val(call.text_out, Text::from_str_cut(name).0)
            },
            Action::SetGlobalKey => self.global_key = int(0).rem_euclid(12) as u8,
            Action::SetGlobalScale => self.global_scale = int(0).max(0),
            Action::SubscribeAsync => {
                let entry = (int(0), int(1), int(2));
                if let Some(slot) = self.async_subs.iter_mut().find(|s| s.0 == entry.0 && s.1 == entry.1) {
                    slot.2 = entry.2;
                } else if self.async_subs.len() < self.async_subs.capacity() {
                    self.async_subs.push(entry);
                }
            },
        })
    }

    /// Routes incoming block events through active Leap & MIDI Tools chains and
    /// advances timed Arp/Phrase steps (zero heap allocations).
    pub(crate) fn enqueue_with_k8_tools(
        &mut self,
        input: &[crate::Timed<crate::Event>],
        frames: usize,
    ) {
        use kontra_behaviour::{ToolEmitBuf, ToolMidiEvent};
        use kontra_events::{Event, HostNote, HostPattern};
        use kontra_time::Frames;

        let scale_bits = self.active_global_scale_bits();
        let gkey = self.global_key;
        let mut leap_buf = ToolEmitBuf::new();
        let mut tool_buf = ToolEmitBuf::new();
        let to_event = |ev: ToolMidiEvent| match ev {
            ToolMidiEvent::NoteOn {
                port,
                channel,
                key,
                velocity,
                tune,
            } => Event::NoteOn {
                note: HostNote {
                    port,
                    channel,
                    key,
                    id: -1,
                    clap: false,
                },
                velocity,
                tune,
            },
            ToolMidiEvent::NoteOff { port, channel, key } => Event::NoteOff(HostPattern {
                port: i32::from(port),
                channel: i32::from(channel),
                key: i32::from(key),
                id: -1,
                clap: false,
            }),
        };

        let rate_f64 = f64::from(self.rate);
        let bpm_f64 = f64::from(self.tempo);
        let mut cursor = 0usize;

        for e in input {
            let ev_off = usize::try_from(e.at.0.saturating_sub(self.now.0))
                .unwrap_or(frames)
                .min(frames);
            if ev_off > cursor && self.extras.tools_chain.is_active() {
                tool_buf.clear();
                self.extras.tools_chain.advance_block(
                    ev_off - cursor,
                    rate_f64,
                    bpm_f64,
                    gkey,
                    scale_bits,
                    &mut tool_buf,
                );
                for &(off, out_ev) in tool_buf.as_slice() {
                    let at = self
                        .now
                        .advance(Frames((cursor as u32).saturating_add(off)));
                    if !self.queue.push(at, crate::Work::Input(to_event(out_ev))) {
                        self.stats.events_refused += 1;
                    }
                }
                cursor = ev_off;
            }

            let tool_ev = match e.body {
                Event::NoteOn {
                    note,
                    velocity,
                    tune,
                } => {
                    if velocity <= 0.0 {
                        Some(ToolMidiEvent::NoteOff {
                            port: note.port,
                            channel: note.channel,
                            key: note.key,
                        })
                    } else {
                        Some(ToolMidiEvent::NoteOn {
                            port: note.port,
                            channel: note.channel,
                            key: note.key,
                            velocity,
                            tune,
                        })
                    }
                }
                Event::NoteOff(p) | Event::NoteOffVelocity(p, _) if p.key >= 0 => {
                    Some(ToolMidiEvent::NoteOff {
                        port: u8::try_from(p.port).unwrap_or(0),
                        channel: u8::try_from(p.channel).unwrap_or(0),
                        key: p.key as u8,
                    })
                }
                Event::NoteOff(p) | Event::NoteOffVelocity(p, _) => {
                    let port = u8::try_from(p.port).unwrap_or(0);
                    let channel = u8::try_from(p.channel).unwrap_or(0);
                    leap_buf.clear();
                    self.extras
                        .leap
                        .all_notes_off(0, port, channel, &mut leap_buf);
                    for &(_, le) in leap_buf.as_slice() {
                        if !self.queue.push(e.at, crate::Work::Input(to_event(le))) {
                            self.stats.events_refused += 1;
                        }
                    }
                    if self.extras.tools_chain.is_active() {
                        tool_buf.clear();
                        self.extras
                            .tools_chain
                            .all_notes_off(0, port, channel, &mut tool_buf);
                        for &(_, out_ev) in tool_buf.as_slice() {
                            if !self.queue.push(e.at, crate::Work::Input(to_event(out_ev))) {
                                self.stats.events_refused += 1;
                            }
                        }
                    }
                    None
                }
                _ => None,
            };
            let Some(te) = tool_ev else {
                if !self.queue.push(e.at, crate::Work::Input(e.body)) {
                    self.stats.events_refused += 1;
                }
                continue;
            };
            leap_buf.clear();
            self.extras.leap.process_event(0, te, &mut leap_buf);
            for &(_, le) in leap_buf.as_slice() {
                if self.extras.tools_chain.is_active() {
                    tool_buf.clear();
                    self.extras.tools_chain.process_event_at(
                        0,
                        le,
                        rate_f64,
                        bpm_f64,
                        gkey,
                        scale_bits,
                        &mut tool_buf,
                    );
                    for &(_, out_ev) in tool_buf.as_slice() {
                        if !self.queue.push(e.at, crate::Work::Input(to_event(out_ev))) {
                            self.stats.events_refused += 1;
                        }
                    }
                } else if !self.queue.push(e.at, crate::Work::Input(to_event(le))) {
                    self.stats.events_refused += 1;
                }
            }
        }

        if frames > cursor && self.extras.tools_chain.is_active() {
            tool_buf.clear();
            self.extras.tools_chain.advance_block(
                frames - cursor,
                rate_f64,
                bpm_f64,
                gkey,
                scale_bits,
                &mut tool_buf,
            );
            for &(off, out_ev) in tool_buf.as_slice() {
                let at = self
                    .now
                    .advance(Frames((cursor as u32).saturating_add(off)));
                if !self.queue.push(at, crate::Work::Input(to_event(out_ev))) {
                    self.stats.events_refused += 1;
                }
            }
        }
    }
}
