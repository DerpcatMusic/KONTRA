//! Zone and sample commands that read what the instrument saved
//! (`get_sample`, `get_zone_status`, `get_loop_par`), the music-information
//! `detect_*` commands, and `redirect_output`.
//!
//! User zones (`set_num_user_zones`, `set_sample`, `set_loop_par`) live
//! sparsely in [`Plan::user_zones`] (while saved zones live in
//! [`Plan::zone_table`]); the host builds their playing zones off the audio
//! thread (`kontra_prepare::user_zones`).

use std::sync::Arc;

use kontra_ir as ir;
use kontra_plan::files::{DetectJob, FileReply, FileRequest};
use kontra_vm::{Action, HostCall, HostValue, Text};

use crate::Engine;
use crate::detect::{self, Audio, Kind};
use crate::queue::Exit;
use crate::script::{host_dispatch, text_val};
use crate::zone_edits::Edit;

/// Longest sample a detection reads: a minute at 48 kHz.
const MAX_FRAMES: u64 = 48_000 * 60;

/// The detection `what` codes of [`DetectJob`].
fn kind_of(what: u8) -> Kind {
    match what {
        0 => Kind::Key,
        1 => Kind::Pitch,
        2 => Kind::Loudness,
        3 => Kind::Peak,
        4 => Kind::Rms,
        5 => Kind::Tempo,
        6 => Kind::SampleType,
        7 => Kind::DrumType,
        _ => Kind::InstrumentType,
    }
}

/// Measures `sample` for `what`; None when it cannot be read or the measure
/// fails. Off the audio thread (it reads the whole file).
#[must_use]
pub fn detect_sample(sample: &ir::Sample, what: u8) -> Option<f64> {
    let kind = kind_of(what);
    let (rate, frames) = kontra_stream::decode(sample, MAX_FRAMES).ok()?;
    let audio = Audio {
        frames: &frames,
        rate,
    };
    match kind {
        Kind::Key => detect::key(&audio).map(f64::from),
        Kind::Pitch => detect::pitch(&audio),
        Kind::Loudness => detect::loudness(&audio, sample.channels),
        Kind::Peak => detect::peak(&audio),
        Kind::Rms => detect::rms(&audio),
        Kind::Tempo => detect::tempo(&audio),
        Kind::SampleType => kontra_behaviour::mir::sample_type(&frames, rate).map(f64::from),
        Kind::DrumType => kontra_behaviour::mir::drum_type(&frames, rate).map(f64::from),
        Kind::InstrumentType => {
            kontra_behaviour::mir::instrument_type(&frames, rate).map(f64::from)
        }
    }
}

/// What a failed detection reads, as the constants `~NI_DETECT_*_INVALID`.
fn invalid(what: u8) -> f64 {
    match kind_of(what) {
        // The reference 8.13 writes -1 for a key it cannot find, not its
        // invalid-key constant (the detect_laws probe); tempo is -1 as well.
        Kind::Key | Kind::SampleType | Kind::DrumType | Kind::InstrumentType | Kind::Tempo => -1.0,
        Kind::Pitch | Kind::Loudness | Kind::Peak | Kind::Rms => 1_000_000.0,
    }
}

/// The cell value of a detection: an integer for the tags, a real's bits else.
fn cell_value(what: u8, value: Option<f64>) -> i64 {
    let v = value.unwrap_or_else(|| invalid(what));
    match kind_of(what) {
        Kind::Key | Kind::SampleType | Kind::DrumType | Kind::InstrumentType => v as i64,
        _ => v.to_bits() as i64,
    }
}

impl Engine {
    /// Applies a user-zone sample or loop edit: inline during `on init` (-1),
    /// otherwise queued for the host and completed asynchronously.
    fn edit_user_zone(&mut self, zone: i32, edit: Edit) -> i32 {
        let user = u32::try_from(zone)
            .ok()
            .filter(|&z| self.plan.is_user_zone(z));
        match (user, self.building) {
            (None, true) => -1,
            (None, false) => self.start_async(Exit::Failed),
            (Some(z), true) => {
                match edit {
                    Edit::Sample(path) => {
                        if let Some(sample) = crate::zone_edits::describe(path.as_str()) {
                            Arc::make_mut(&mut self.plan).set_user_sample(z, Arc::new(sample));
                        }
                    }
                    Edit::Loop(i, p, v) => {
                        Arc::make_mut(&mut self.plan).set_user_loop(z, i, p, v);
                    }
                    Edit::Par(_, _) => {}
                }
                -1
            }
            (Some(z), false) => self.queue_zone_edit(z, edit),
        }
    }

    /// The zone commands above; None for any other action.
    pub(crate) fn zone_call(&mut self, call: &mut HostCall<'_>) -> Option<HostValue> {
        use Action::*;
        let int = |i: usize| call.ints.get(i).map_or(0, |&v| v as i32);
        let z0 = || u32::try_from(int(0)).ok();
        host_dispatch!(opt call.action, {
            GetSample => {
                let what = int(1);
                let mut text = Text::EMPTY;
                if let Some(p) = z0().and_then(|id| self.plan.zone_sample(id)) {
                    let p = &p.file;
                    let part = match what {
                        // $NI_FILE_NAME: without folder or extension.
                        0 => p.file_stem().map(|s| s.to_string_lossy()),
                        1 | 2 => Some(p.to_string_lossy()),
                        _ => p.extension().map(|e| e.to_string_lossy()),
                    };
                    let part = part.as_deref().unwrap_or("");
                    // $NI_FILE_FULL_PATH uses forward slashes, the _OS one the system's.
                    if what == 1 {
                        for (i, piece) in part.split('\\').enumerate() {
                            if i > 0 && !text.push("/") || !text.push(piece) {
                                break;
                            }
                        }
                    } else {
                        text = Text::from_str_cut(part).0;
                    }
                }
                text_val(call.text_out, text)
            },
            // The zone at an index of the instrument's list; -1 past its end.
            GetZoneId => usize::try_from(int(0))
                .ok()
                .and_then(|i| self.plan.zone_id_at(i))
                .and_then(|id| i32::try_from(id).ok())
                .unwrap_or(-1),
            // Every zone the instrument saved, played or not.
            GetNumZones => self.plan.zone_count(),
            // 1 when the zone has no sample (an empty user zone), else 0.
            IsZoneEmpty => i32::from(
                z0().is_none_or(|id| self.plan.zone_sample(id).is_none()),
            ),
            // The whole sample, microseconds; -1 for a zone the instrument lacks.
            GetSampleLength => z0().and_then(|id| self.plan.zone_sample_length_us(id)).unwrap_or(-1),
            // Zone slice queries (microseconds and slice indices); unsliced/absent -> 0.
            NumSlicesZone => z0().map_or(0, |id| self.plan.zone_num_slices(id)),
            ZoneSliceStart => z0().map_or(0, |id| self.plan.zone_slice_start_us(id, int(1))),
            ZoneSliceLength => z0().map_or(0, |id| self.plan.zone_slice_length_us(id, int(1))),
            ZoneSliceIdxLoopStart => z0().map_or(0, |id| self.plan.zone_slice_loop_start(id, int(1))),
            ZoneSliceIdxLoopEnd => z0().map_or(0, |id| self.plan.zone_slice_loop_end(id, int(1))),
            ZoneSliceLoopCount => z0().map_or(0, |id| self.plan.zone_slice_loop_count(id, int(1))),
            GetZoneStatus => {
                let id = z0();
                let group = id.and_then(|z| self.plan.zone_group(z)).map(|g| g as usize);
                // $NI_ZONE_STATUS_EMPTY 0 (a user zone with no sample), _LOADED 1,
                // _PURGED 2; a zone the instrument lacks reads purged.
                match group {
                    None => 2,
                    Some(_) if id.is_some_and(|z| self.plan.is_empty_user_zone(z)) => 0,
                    Some(g) if self.groups.get(g).is_some_and(|g| g.purged) => 2,
                    Some(_) => 1,
                }
            },
            // -1 past the eighth loop; the modes of a saved loop are unmeasured.
            GetLoopPar => z0().map_or(0, |id| self.plan.zone_loop_par(id, int(1), int(2))),
            SetSample => {
                let path = call.texts.first().copied().unwrap_or(Text::EMPTY);
                self.edit_user_zone(int(0), Edit::Sample(path))
            },
            SetLoopPar => self.edit_user_zone(int(0), Edit::Loop(int(1), int(2), int(3))),
            // Only `on init` makes user zones.
            SetNumUserZones => {
                if self.building {
                    Arc::make_mut(&mut self.plan).make_user_zones(usize::try_from(int(0)).unwrap_or(0));
                } else {
                    self.count_unhandled(call.action);
                }
            },
            NumUserZones => self.plan.user_zone_ids().count(),
            UserZoneIds => usize::try_from(int(0))
                .ok()
                .and_then(|i| self.plan.user_zone_ids().nth(i))
                .and_then(|id| i32::try_from(id).ok())
                .unwrap_or(-1),
            GetSelZonesIdx => {
                let base = usize::try_from(int(0)).unwrap_or(usize::MAX);
                let len = usize::try_from(int(1)).unwrap_or(0);
                if let Some(cells) = call.cells.get_mut(base..) {
                    let active = self.voices.iter().take(self.live_end).filter_map(|s| {
                        s.voice
                            .is_active()
                            .then(|| self.plan.zones.get(s.zone).map(|z| i64::from(z.id)))
                            .flatten()
                    });
                    kontra_behaviour::script_state::fill_selected_zones(
                        &self.extras.selected_zones,
                        active,
                        cells,
                        len,
                    );
                }
            },
            DetectKey | DetectPitch | DetectLoudness | DetectPeak | DetectRms | DetectTempo
            | DetectSampleType | DetectDrumType | DetectInstrumentType => {
                let what = match call.action {
                    DetectKey => 0,
                    DetectPitch => 1,
                    DetectLoudness => 2,
                    DetectPeak => 3,
                    DetectRms => 4,
                    DetectTempo => 5,
                    DetectSampleType => 6,
                    DetectDrumType => 7,
                    _ => 8,
                };
                let (zone, cell) = (int(0), u32::try_from(int(1)).unwrap_or(u32::MAX));
                let sample = u32::try_from(zone)
                    .ok()
                    .and_then(|id| self.plan.zone_sample(id))
                    .cloned();
                if self.building {
                    // Under construction (off the audio thread): measured at once.
                    // A zone with no sample leaves the variable as it was.
                    let value = sample.map(|s| detect_sample(&s, what));
                    if let (Some(c), Some(value)) = (call.cells.get_mut(cell as usize), value) {
                        *c = cell_value(what, value);
                    }
                    -1
                } else if let Some(z) = u32::try_from(zone).ok().filter(|_| sample.is_some()) {
                    let request = FileRequest {
                        len: 1,
                        detect: Some(DetectJob { zone: z, what, cell }),
                        ..self.base_file_request()
                    };
                    self.request_file(request)
                } else {
                    if let Some(c) = call.cells.get_mut(cell as usize) {
                        *c = cell_value(what, None);
                    }
                    self.start_async(Exit::Failed)
                }
            },
            RedirectOutput => {
                // 1=MASTER_OUT (main bus 0), 2=AUX_OUT (AUX_REDIRECT_BIT|idx), 3=BUS_OUT (idx+1), 0=DEFAULT.
                let (buses, kind, idx) = (self.buses.len(), int(1), int(2));
                let (to, out_type, out_index) = match kind {
                    3 => usize::try_from(idx)
                        .ok()
                        .and_then(|n| u8::try_from(n + 1).ok())
                        .filter(|&b| usize::from(b) < buses)
                        .map_or((None, 0, 0), |b| (Some(b), 3, idx)),
                    2 => usize::try_from(idx)
                        .ok()
                        .filter(|&a| a < crate::AUX_CHANNELS)
                        .map_or((None, 0, 0), |a| (Some(crate::AUX_REDIRECT_BIT | a as u8), 2, idx)),
                    1 => (Some(0), 1, idx.max(0)),
                    _ => (None, 0, 0),
                };
                self.each(int(0), |n| {
                    n.redirect = to;
                    n.output_type = out_type;
                    n.output_index = out_index;
                });
            },
        })
    }

    /// A detection's answer: the value lands in its variable and `on
    /// async_complete` follows. Returns whether the reply was a detection.
    pub(crate) fn detect_done(&mut self, reply: &FileReply) -> bool {
        let r = reply.request;
        let Some(job) = r.detect else { return false };
        let value = cell_value(job.what, reply.detected);
        let exit = match self.vm_mut(r.slot) {
            Some(vm) => {
                vm.set_cell(job.cell as usize, value);
                Exit::from(reply.detected.is_some())
            }
            None => Exit::Failed,
        };
        self.queue_async(r.slot, r.id, exit);
        true
    }
}
