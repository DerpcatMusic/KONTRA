//! A multi (`.nkm`): its bank's slots, each an instrument of its own; and
//! an instrument bank (`.nkb`), read as a multi of one slot.
//!
//! The bank (chunk 0x03) holds a slot list of up to 64 program containers;
//! each holds a program list (0x36) of up to 128 programs, each under the
//! MIDI program change that selects it, stored as an `.nki` stores its
//! program. An instrument bank is one such program container at the root.
//! Every program is cut out as its own chunk and translated as an
//! instrument, with the file's file table beside it: a slot's first
//! program is the instrument it plays, the others its bank.
//!
//! Where a slot listens and plays (measured with the native oracle: a multi
//! Kontakt 8 built with known channels, outputs, volumes and pans, saved and
//! read back; `tools/kontakt-oracle/probes/multi_slots.lua`):
//! - its MIDI channel is the first u16 of its entry in the bank's slot table
//!   (chunk 0x48, 64 entries of 24 or 28 bytes by version): 0 is Omni, 1 to
//!   64 channels 1 to 16 of ports A to D;
//! - its output is the low u16 of the last u32 of its container's private
//!   record (Kontakt's reader resolves it through the output table);
//! - its volume and pan are its program's own (2^(dB/6) and percent/100),
//!   which the instrument translation already reads.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use kontra_ir as ir;
use ni_file::kontakt::objects::{
    Bank, FNTableImpl, FileNameListPreK51, MidiPortMaps, MultiSlots, OutputConfiguration, Program,
    ProgramContainer,
};
use ni_file::kontakt::{Chunk, KontaktChunks, StructuredObject};

use crate::{Error, container, laws, translate};

const PROGRAM: u16 = 0x28;
const PROGRAM_CONTAINER: u16 = 0x29;
const ZONE_LIST: u16 = 0x34;
const PROGRAM_LIST: u16 = 0x36;
const FILE_TABLE: u16 = 0x4b;
const OLD_FILE_TABLE: u16 = 0x3d;
const OUTPUT_CONFIGURATION: u16 = 0x3e;
const SLOT_TABLE: u16 = 0x48;
const MIDI_PORT_MAPS: u16 = 0x49;
const SESSION_STATE: u16 = 0x0f02;
const SCRIPT: u16 = 0x06;

/// Bank-level master settings decoded from `Bank` (`0x03`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BankMaster {
    pub name: String,
    pub volume_db: f32,
    pub tune: f64,
    pub tempo: i32,
}

/// One output/aux mixer channel strip decoded from `BOutputConfiguration` (`0x3e`).
#[derive(Clone, Debug, PartialEq)]
pub struct OutputStrip {
    pub index: usize,
    pub name: String,
    pub channels: u16,
    /// `-1` on main strips; 0-based aux index on aux strips.
    pub routing: i16,
    pub level: f32,
    pub fx: Vec<Option<ir::Effect>>,
}

/// One slot of a multi: where it sits and the instrument it holds.
#[derive(Debug)]
pub struct Slot {
    /// Its place in the multi, 0 to 63.
    pub index: u16,
    /// The program it plays: the first of its program list.
    pub instrument: ir::Instrument,
    /// The MIDI program change that selects [`Self::instrument`] (0 to 127).
    pub program: u16,
    /// The slot's other programs when it holds an instrument bank (`.nkb`):
    /// each with the program change that selects it, in list order.
    pub bank: Vec<(u16, ir::Instrument)>,
    /// The MIDI channel it listens on: 0 for every channel, else 1 to 64
    /// (channels 1 to 16 of ports A to D).
    pub channel: u16,
    /// Per-slot byte flag from `MultiSlots` (`0x48`).
    pub midi_flag: u8,
    /// Per-slot extra `u32` routing/aux values from `MultiSlots` (`0x48`).
    pub slot_values: Vec<u32>,
    /// The stereo output it plays into, from 0.
    pub output: u16,
    /// Whether it sounds itself: a zone plays something other than digital
    /// silence. One that does not is a MIDI player ([`fold_players`]).
    pub sounds: bool,
    /// Name of the missing Kontakt factory tool (e.g. `Chords 1.0`) when this
    /// slot references an uninstalled `Tools/*.nkr` resource container.
    pub uninstalled_tool: Option<String>,
}

/// A multi's decoded slots, multi scripts, bank/output/MIDI/session metadata,
/// and per-slot load failures, read from the `.nkm` (or `.nkb`).
#[derive(Debug)]
pub struct Multi {
    pub slots: Vec<Slot>,
    pub scripts: Vec<ir::Script>,
    pub script_diagnostics: Vec<ir::Diagnostic>,
    pub master: BankMaster,
    pub outputs: Vec<OutputStrip>,
    pub channel_map: Vec<u32>,
    pub midi_ports: Option<[Vec<u32>; 4]>,
    pub session_state: Option<Vec<u8>>,
    pub failed: Vec<String>,
}

/// What a multi or bank file holds at its root: a multi's bank (0x03) of
/// up to 64 slots, or an instrument bank's single program container (0x29)
/// whose program list holds up to 128 programs, one per program change.
enum Root {
    Bank(Bank),
    Container(ProgramContainer),
}

impl Root {
    fn of(path: &Path, chunks: &KontaktChunks) -> Result<Self, Error> {
        let decode = |what| move |e: ni_file::Error| Error::new(path, what, e);
        if let Some(bank) = chunks.find_first(ni_file::kontakt::objects::KONTAKT_BANK_ID) {
            return Bank::try_from(bank).map(Self::Bank).map_err(decode("bank"));
        }
        if let Some(container) = chunks.find_first(PROGRAM_CONTAINER) {
            return (ProgramContainer::try_from(container))
                .map(Self::Container)
                .map_err(decode("program container"));
        }
        Err(Error::new(path, "multi", "no bank or program container"))
    }
}

/// Whether a chunk stream is a multi or an instrument bank rather than a
/// single instrument: it has no program of its own at its root.
pub(crate) fn is_multi_stream(chunks: &KontaktChunks) -> bool {
    chunks.find_first(PROGRAM).is_none()
        && (chunks.find_first(ni_file::kontakt::objects::KONTAKT_BANK_ID))
            .or_else(|| chunks.find_first(PROGRAM_CONTAINER))
            .is_some()
}

/// Reads both slots and multi scripts of the multi at `path` in one open/decrypt
/// pass; with `only`, keeps only that slot. `installs`: paths inside Kontakt
/// installations (their executables), where a slot's own resource container
/// may be ([`slots`]).
///
/// An instrument bank (`.nkb`) reads as a multi of one slot (0, every
/// channel, the first output) holding all its programs.
///
/// # Errors
/// When the file is not a multi or bank this can read.
pub fn load(path: &Path, only: Option<u16>, installs: &[PathBuf]) -> Result<Multi, Error> {
    crate::register_codecs();
    let (chunks, monolith, encrypted) = container::opened(path)?;
    from_chunks(path, &chunks, monolith, encrypted, only, installs)
}

/// [`load`] of a chunk stream already opened.
pub(crate) fn from_chunks(
    path: &Path,
    chunks: &KontaktChunks,
    monolith: Option<crate::container::Monolith>,
    encrypted: Option<bool>,
    only: Option<u16>,
    installs: &[PathBuf],
) -> Result<Multi, Error> {
    let root = Root::of(path, chunks)?;
    let mut notes = kontra_format::Notes::default();
    let scripts = match &root {
        Root::Bank(bank) => scripts_from_bank(path, bank, &mut notes)?,
        Root::Container(_) => Vec::new(),
    };
    let meta = match &root {
        Root::Bank(bank) => bank_metadata(bank, &mut notes),
        Root::Container(_) => BankMetadata::default(),
    };
    let (slots, failed) =
        slots_from_root(path, chunks, &root, monolith, encrypted, only, installs)?;
    Ok(Multi {
        slots,
        scripts,
        script_diagnostics: notes.finish(),
        master: meta.master,
        outputs: meta.outputs,
        channel_map: meta.channel_map,
        midi_ports: meta.midi_ports,
        session_state: meta.session_state,
        failed,
    })
}

#[derive(Default)]
struct BankMetadata {
    master: BankMaster,
    outputs: Vec<OutputStrip>,
    channel_map: Vec<u32>,
    midi_ports: Option<[Vec<u32>; 4]>,
    session_state: Option<Vec<u8>>,
}

fn bank_metadata(bank: &Bank, notes: &mut kontra_format::Notes) -> BankMetadata {
    let master = bank
        .params()
        .map(|p| BankMaster {
            name: p.name,
            volume_db: laws::KONTAKT_DB * (p.master_volume.max(1e-6).log2() * 6.0),
            tune: laws::semitones(p.master_tune),
            tempo: p.master_tempo,
        })
        .unwrap_or_default();
    let (outputs, channel_map) = bank
        .0
        .find_first(OUTPUT_CONFIGURATION)
        .and_then(|c| OutputConfiguration::try_from(c).ok())
        .map_or_else(Default::default, |cfg| {
            let strips = cfg
                .partitions
                .into_iter()
                .map(|p| {
                    let fx =
                        p.fx.iter()
                            .enumerate()
                            .map(|(i, c)| {
                                crate::effects::translate_chunk(
                                    c,
                                    &format!("multi output {} slot {i}", p.name),
                                    notes,
                                )
                            })
                            .collect();
                    OutputStrip {
                        index: p.index,
                        name: p.name,
                        channels: p.channels,
                        routing: p.routing,
                        level: p.level,
                        fx,
                    }
                })
                .collect();
            (strips, cfg.channel_map)
        });
    let midi_ports = bank
        .0
        .find_first(MIDI_PORT_MAPS)
        .and_then(|c| MidiPortMaps::try_from(c).ok())
        .map(|m| m.0);
    let session_state = bank.0.find_first(SESSION_STATE).map(|c| c.data.clone());
    BankMetadata {
        master,
        outputs,
        channel_map,
        midi_ports,
        session_state,
    }
}

/// The one instrument a multi or bank stream gives where a single
/// instrument is asked for (a format load): its first sounding slot's first
/// program, else its first slot's. What that leaves out (other slots, other
/// programs of a bank) is a diagnostic naming each, so nothing is dropped
/// silently.
pub(crate) fn instrument(
    path: &Path,
    chunks: &KontaktChunks,
    monolith: Option<crate::container::Monolith>,
    encrypted: Option<bool>,
) -> Result<ir::Instrument, Error> {
    let Multi {
        mut slots,
        scripts,
        script_diagnostics,
        failed,
        ..
    } = from_chunks(path, chunks, monolith, encrypted, None, &[])?;
    let at = (slots.iter().position(|s| s.sounds)).unwrap_or(0);
    if slots.is_empty() {
        if failed.is_empty() {
            let mut instrument = ir::Instrument::DEFAULT;
            instrument.diagnostics = script_diagnostics;
            instrument.name = path
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            instrument.diagnostics.push(ir::Diagnostic {
                impact: ir::Impact::Latent,
                feature: "empty multi".into(),
                detail: "multi has no instrument slots".into(),
            });
            for script in scripts {
                instrument.diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Audible,
                    feature: "multi script".into(),
                    detail: format!("{} (load as a multi)", script.name),
                });
            }
            return Ok(instrument);
        }
        return Err(Error::new(
            path,
            "multi",
            format!("no slot loads: {failed:?}"),
        ));
    }
    let chosen = slots.remove(at);
    let mut instrument = chosen.instrument;
    instrument.diagnostics.extend(script_diagnostics);
    let mut note = |impact, feature: &str, detail: String| {
        instrument.diagnostics.push(ir::Diagnostic {
            impact,
            feature: feature.into(),
            detail,
        });
    };
    for (program, other) in &chosen.bank {
        note(
            ir::Impact::Latent,
            "bank program",
            format!("program change {program}: {} (load as a multi)", other.name),
        );
    }
    for slot in &slots {
        note(
            ir::Impact::Broken,
            "multi slot",
            format!(
                "slot {} on channel {}: {} (load as a multi)",
                slot.index + 1,
                slot.channel,
                slot.instrument.name
            ),
        );
    }
    for failure in failed {
        note(ir::Impact::Broken, "multi slot", failure);
    }
    for script in scripts {
        note(
            ir::Impact::Audible,
            "multi script",
            format!("{} (load as a multi)", script.name),
        );
    }
    Ok(instrument)
}

/// The slots of the multi at `path`, in slot order; with `only`, that slot
/// alone.
///
/// A slot whose resource container the multi's file table names under a
/// Kontakt installation (a factory tool such as Chords, which Conflux's
/// multis put in front of the synth) is translated against that container,
/// not the multi's library: its scripts' data comes from there, and each
/// keeps that container's folder ([`ir::Script::container`]).
/// `installs`: paths inside installations (their executables).
///
/// # Errors
/// When the file is not a multi this can read; a slot whose instrument
/// cannot be translated is left out of the list with its reason.
pub fn slots(
    path: &Path,
    only: Option<u16>,
    installs: &[PathBuf],
) -> Result<(Vec<Slot>, Vec<String>), Error> {
    let (chunks, monolith, encrypted) = container::opened(path)?;
    let root = Root::of(path, &chunks)?;
    slots_from_root(path, &chunks, &root, monolith, encrypted, only, installs)
}

fn slots_from_root(
    path: &Path,
    chunks: &KontaktChunks,
    root: &Root,
    monolith: Option<crate::container::Monolith>,
    encrypted: Option<bool>,
    only: Option<u16>,
    installs: &[PathBuf],
) -> Result<(Vec<Slot>, Vec<String>), Error> {
    let decode = |what| move |e: ni_file::Error| Error::new(path, what, e);
    let list;
    let (containers, slot_table): (Vec<(u16, &StructuredObject)>, _) = match root {
        Root::Bank(bank) => {
            list = bank.slot_list().map_err(decode("slot list"))?;
            let mut containers: Vec<_> = (list.slots.iter()).map(|(i, c)| (*i, &c.0)).collect();
            containers.sort_unstable_by_key(|(i, _)| *i);
            (containers, bank.0.find_first(SLOT_TABLE))
        }
        Root::Container(container) => (vec![(0, &container.0)], None),
    };
    let table = (chunks.find_first(FILE_TABLE)).or_else(|| chunks.find_first(OLD_FILE_TABLE));
    let special = chunks
        .find_first(FILE_TABLE)
        .and_then(|t| FNTableImpl::try_from(t).ok())
        .map(|t| t.special_filetable)
        .or_else(|| {
            chunks
                .find_first(OLD_FILE_TABLE)
                .and_then(|t| FileNameListPreK51::try_from(t).ok())
                .map(|t| t.special_filetable)
        })
        .unwrap_or_default();
    let parsed_slots = slot_table
        .and_then(|t| MultiSlots::try_from(t).ok())
        .map(|ms| ms.0);
    let stride = slot_table.map_or(0, |t| t.data.len() / 64);
    let channel = |index: u16| -> u16 {
        if let Some(m) = parsed_slots
            .as_ref()
            .and_then(|s| s.get(usize::from(index)))
        {
            return u16::from_le_bytes([m.midi_channel, m.flag]);
        }
        let at = usize::from(index) * stride;
        let bytes = slot_table.and_then(|t| t.data.get(at..at + 2));
        bytes
            .and_then(|b| b.try_into().ok())
            .map_or(0, u16::from_le_bytes)
    };
    let slot_meta = |index: u16| -> (u8, Vec<u32>) {
        parsed_slots
            .as_ref()
            .and_then(|s| s.get(usize::from(index)))
            .map_or((0, Vec::new()), |m| (m.flag, m.values.clone()))
    };
    let translate = |program: Chunk| -> Result<(ir::Instrument, Option<String>), Error> {
        let tool_ref = tool_container_ref(&program, &special);
        let tool = tool_ref.and_then(|relative| resolve_tool_container(relative, installs));
        let at = tool.as_ref().map_or(path, PathBuf::as_path);
        let table = table.map(|t| Chunk {
            id: t.id,
            data: t.data.clone(),
        });
        let stream = KontaktChunks([Some(program), table].into_iter().flatten().collect());
        let mut instrument =
            translate::instrument(at, &stream, monolith.clone(), &[], encrypted, None)?;
        let folder = tool.as_deref().and_then(Path::parent);
        let missing_tool = tool
            .is_none()
            .then_some(tool_ref)
            .flatten()
            .filter(|r| {
                r.components().any(|c| {
                    matches!(c, std::path::Component::Normal(seg) if seg.eq_ignore_ascii_case("tools"))
                })
            })
            .map(|r| {
                r.file_stem()
                    .or_else(|| r.file_name())
                    .map_or_else(|| r.display().to_string(), |s| s.to_string_lossy().into_owned())
            });
        for s in &mut instrument.scripts {
            s.container = folder.map(Path::to_path_buf);
            if missing_tool.is_some() {
                fill_missing_tool_text_arrays(&s.source, &mut s.data);
            }
        }
        Ok((instrument, missing_tool))
    };
    let want_channel = only.map(channel);
    let (mut slots, mut failed) = (Vec::new(), Vec::new());
    for (index, container) in containers {
        // When `only` asks for one slot, skip other slots that cannot fold into
        // it: either they do not feed `want`'s MIDI channel, or their first
        // program clearly holds a full sounding zone map rather than a MIDI
        // player tool (0 zones or a single ghost-sample zone).
        if let Some(want) = only
            && index != want
            && want_channel.is_some_and(|wc| !hears(wc, channel(index)))
        {
            continue;
        }
        let (mut programs, broken) = container
            .find_first(PROGRAM_LIST)
            .map(|l| programs(&l.data))
            .unwrap_or_default();
        if let Some(why) = broken {
            failed.push(format!("slot {}: program list: {why}", index + 1));
        }
        if let Some(want) = only
            && index != want
        {
            // Non-target slots only matter if their first program is a silent
            // MIDI player; skip translating clearly sounding instruments and
            // ignore extra bank programs.
            if programs
                .first()
                .and_then(|(_, chunk)| program_zone_count(chunk))
                .is_some_and(|n| n > 4)
            {
                continue;
            }
            programs.truncate(1);
        }
        let mut translated = Vec::with_capacity(programs.len());
        let mut first_uninstalled_tool = None;
        for (program, chunk) in programs {
            match translate(chunk) {
                Ok((instrument, missing_tool)) => {
                    if translated.is_empty() {
                        first_uninstalled_tool = missing_tool;
                    }
                    translated.push((program, instrument));
                }
                Err(e) => failed.push(format!("slot {} program {program}: {e}", index + 1)),
            }
        }
        if translated.is_empty() {
            failed.push(format!("slot {}: no program", index + 1));
            continue;
        }
        let (program, instrument) = translated.remove(0);
        let (midi_flag, slot_values) = slot_meta(index);
        slots.push(Slot {
            index,
            sounds: sounds(&instrument),
            uninstalled_tool: first_uninstalled_tool,
            instrument,
            program,
            bank: translated,
            channel: channel(index),
            midi_flag,
            slot_values,
            output: output(&container.private_data),
        });
    }
    fold_players(&mut slots);
    slots.retain(|s| only.is_none_or(|o| o == s.index));
    Ok((slots, failed))
}

/// Relative resource-container path recorded on `program`, when safe (normal
/// components only).
fn tool_container_ref<'a>(program: &Chunk, special: &'a HashMap<u32, String>) -> Option<&'a Path> {
    let record = Program::try_from(program).ok()?.public_record().ok()?;
    let at = u32::try_from(record.resource_container_filename_ref?).ok()?;
    let relative = Path::new(special.get(&at)?);
    (relative.components())
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then_some(relative)
}

/// Slot `program`'s resource container when `relative` exists under a Kontakt
/// installation found above one of `installs`
/// (`Content/Tools/Chords/Samples/Chords 1.0.nkr`).
///
/// A container named relative to the multi's library (`Samples/x.nkr`) is
/// no file under an installation and gives `None`.
fn resolve_tool_container(relative: &Path, installs: &[PathBuf]) -> Option<PathBuf> {
    (installs.iter())
        .flat_map(|p| p.ancestors().skip(1))
        .map(|root| root.join(relative))
        .find(|at| at.is_file())
}

/// Zone count stored in `program`'s `ZoneList` (`0x34`) header without running
/// full instrument translation.
fn program_zone_count(program: &Chunk) -> Option<u32> {
    let parsed = Program::try_from(program).ok()?;
    let zones = parsed.0.find_first(ZONE_LIST)?;
    let head: [u8; 4] = zones.data.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(head))
}

/// For a Kontakt factory MIDI tool (such as `Chords`) whose external `.nkr`
/// container is not installed on this machine, register empty `.nka` headers
/// for literal `load_array(!name, 2)` text tables missing from `data` so
/// `on init` leaves those optional lookup tables cleanly empty instead of
/// reporting `LoadArray` as an unhandled KSP action.
fn fill_missing_tool_text_arrays(source: &str, data: &mut Vec<(String, Vec<u8>)>) {
    for call in split_ascii_ci(source, "load_array(") {
        let Some((array, mode)) = call.split_once(')').and_then(|(a, _)| a.split_once(',')) else {
            continue;
        };
        let raw = array.trim();
        let Some(stem_raw) = raw.strip_prefix('!') else {
            continue;
        };
        let stem = stem_raw.to_ascii_lowercase();
        if mode.trim() != "2" || stem.is_empty() || data.iter().any(|(s, _)| *s == stem) {
            continue;
        }
        data.push((stem, format!("{raw}\n").into_bytes()));
    }
}

/// Whether a zone of `instrument` plays something other than digital
/// silence. Kontakt's Chords tool has one zone, on `ghost sample.wav`: half
/// a second of zeros.
fn sounds(instrument: &ir::Instrument) -> bool {
    (instrument.groups.iter()).flat_map(|g| &g.zones).any(|z| {
        instrument
            .samples
            .get(z.sample)
            .is_none_or(|s| !silent_wav(s))
    })
}

/// Whether `sample` is a plain WAV file of at most 1 MiB whose sample data
/// is all zero bytes in an encoding where zero is silence (PCM of 16 bits
/// or more, or float; 8-bit PCM is unsigned, its silence 0x80). Anything
/// else (encrypted, inside an archive, compressed, larger) counts as
/// sound, unread.
fn silent_wav(sample: &ir::Sample) -> bool {
    const LIMIT: u64 = 1 << 20;
    let plain = sample.keystream.is_none() && sample.raw.is_none() && sample.offset == 0;
    let wav = (sample.file.extension()).is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    let small = std::fs::metadata(&sample.file).is_ok_and(|m| m.is_file() && m.len() <= LIMIT);
    if !(plain && sample.len.is_none() && wav && small) {
        return false;
    }
    let Ok(bytes) = std::fs::read(&sample.file) else {
        return false;
    };
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return false;
    }
    let mut at = 12;
    let mut zero_is_silence = false;
    while let (Some(id), Some(size)) = (bytes.get(at..at + 4), bytes.get(at + 4..at + 8)) {
        let size = size.try_into().map_or(0, u32::from_le_bytes) as usize;
        let body = at + 8;
        if id == b"fmt " {
            let u16_at = |n: usize| {
                (bytes.get(body + n..body + n + 2))
                    .and_then(|b| b.try_into().ok())
                    .map(u16::from_le_bytes)
            };
            // Format tag 1 is PCM, 3 IEEE float; bits per sample at 14.
            zero_is_silence = match (u16_at(0), u16_at(14)) {
                (Some(1), Some(bits)) => bits > 8,
                (Some(3), _) => true,
                _ => false,
            };
        }
        if id == b"data" {
            let data = bytes.get(body..body.saturating_add(size).min(bytes.len()));
            return zero_is_silence && data.is_some_and(|d| d.iter().all(|b| *b == 0));
        }
        // Chunks are padded to an even size.
        at = body.saturating_add(size).saturating_add(size & 1);
    }
    false
}

/// Whether a slot on channel `a` hears notes made by one on `b` (0 is
/// every channel).
fn hears(a: u16, b: u16) -> bool {
    a == 0 || b == 0 || a == b
}

/// Notes a slot's scripts make (`play_note`) reach the slots that listen
/// on its channel. A slot that sounds nothing (a MIDI player, as Conflux's
/// factory multis put in front of the synth) is that: its scripts run in
/// front of each sounding slot on its channel, in slot order, where the
/// notes they make reach the slots after them as the slot's own; it then
/// is no slot of its own. A chain only feeds the slots after it, so no
/// slot ever hears its own notes.
///
/// A player no sounding slot hears stays, as does every slot of a multi
/// that sounds nothing at all.
fn fold_players(slots: &mut Vec<Slot>) {
    if slots.iter().all(|s| !s.sounds) {
        return;
    }
    let heard = |s: &Slot, slots: &[Slot]| {
        !s.sounds && (slots.iter()).any(|t| t.sounds && hears(t.channel, s.channel))
    };
    let places = |i: &ir::Instrument| i.scripts.iter().map(|s| s.slot).collect::<Vec<_>>();
    let players: Vec<(u16, Vec<ir::Script>, Vec<usize>)> = (slots.iter())
        .filter(|s| heard(s, slots) && s.uninstalled_tool.is_none())
        .map(|s| {
            let mut scripts = s.instrument.scripts.clone();
            let ch = (s.channel > 0).then(|| ((s.channel - 1) % 16) as u8);
            for script in &mut scripts {
                script.player = true;
                script.midi_channel = ch;
            }
            (s.channel, scripts, places(&s.instrument))
        })
        .collect();
    let skipped_tools: Vec<(u16, String)> = (slots.iter())
        .filter(|s| heard(s, slots))
        .filter_map(|s| Some((s.channel, s.uninstalled_tool.clone()?)))
        .collect();
    let folded: Vec<u16> = (slots.iter())
        .filter(|s| heard(s, slots))
        .map(|s| s.index)
        .collect();
    slots.retain(|s| !folded.contains(&s.index));
    for slot in slots.iter_mut().filter(|s| s.sounds) {
        for (ch, tool_name) in &skipped_tools {
            if hears(slot.channel, *ch) {
                slot.instrument.diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Audible,
                    feature: "uninstalled tool".into(),
                    detail: format!(
                        "skipped uninstalled Kontakt factory MIDI tool '{tool_name}' so '{}' can sound",
                        slot.instrument.name
                    ),
                });
            }
        }
        let mut chain: Vec<ir::Script> = (players.iter())
            .filter(|(c, ..)| hears(slot.channel, *c))
            .flat_map(|(_, scripts, _)| scripts.iter().cloned())
            .collect();
        // Presets save values by script place: each keeps its own.
        for (n, s) in chain.iter_mut().enumerate() {
            s.slot = n;
        }
        slot.instrument.script_places = (players.iter())
            .filter(|(c, ..)| hears(slot.channel, *c))
            .chain([&(0, Vec::new(), places(&slot.instrument))])
            .enumerate()
            .flat_map(|(of, (.., places))| places.iter().map(move |&p| (of, p)))
            .collect();
        let ahead = chain.len();
        for s in &mut slot.instrument.scripts {
            s.slot += ahead;
        }
        chain.append(&mut slot.instrument.scripts);
        slot.instrument.scripts = chain;
    }
}

/// The output a slot's container names: the low half of its private
/// record's last u32 (its high half is the output's channel count).
fn output(private: &[u8]) -> u16 {
    let n = private.len();
    private
        .get(n.saturating_sub(4)..n.saturating_sub(2))
        .and_then(|b| b.try_into().ok())
        .map_or(0, u16::from_le_bytes)
}

/// The multi script slots of the multi at `path` that hold a script, in
/// slot order: KSP that sees the rack's MIDI before its instruments do
/// (`on midi_in`).
///
/// # Errors
/// When the file is not a multi this can read.
pub fn scripts(path: &Path) -> Result<Vec<ir::Script>, Error> {
    scripts_with_diagnostics(path).map(|(scripts, _)| scripts)
}

/// Reads only the multi's script chain and source failures for session restore.
///
/// # Errors
/// When the file is not a readable multi.
pub fn scripts_with_diagnostics(
    path: &Path,
) -> Result<(Vec<ir::Script>, Vec<ir::Diagnostic>), Error> {
    let (chunks, _, _) = container::opened(path)?;
    let mut notes = kontra_format::Notes::default();
    let scripts = match Root::of(path, &chunks)? {
        Root::Bank(bank) => scripts_from_bank(path, &bank, &mut notes)?,
        Root::Container(_) => Vec::new(),
    };
    Ok((scripts, notes.finish()))
}

fn scripts_from_bank(
    path: &Path,
    bank: &Bank,
    notes: &mut kontra_format::Notes,
) -> Result<Vec<ir::Script>, Error> {
    let mut out = Vec::new();
    let mut resources = None;
    let (links, _) = crate::links::links(&bank.0.private_data);
    for (slot, chunk) in (bank.0.children.iter().filter(|c| c.id == SCRIPT)).enumerate() {
        let script = ni_file::kontakt::objects::BParScript::try_from(chunk)
            .and_then(|s| s.params())
            .map_err(|e| Error::new(path, "multi script", e))?;
        if script.bypass {
            continue;
        }
        let linked = script
            .textfile_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(|file| {
                let res = resources.get_or_insert_with(|| crate::resources::Resources::open(path));
                (file, crate::translate::read_linked_script(file, res))
            });
        if let Some(text) = crate::translate::resolve_script_source(
            slot,
            script.description.as_deref(),
            script.text,
            linked,
            notes,
        ) {
            let data = multi_script_data(&text, path, &mut resources);
            out.push(ir::Script {
                name: script.description.unwrap_or_default(),
                slot,
                dialect: ir::Dialect::Ksp,
                source: text,
                saved: script.persistent,
                data,
                links: links
                    .iter()
                    .filter(|(s, _)| usize::from(*s) == slot)
                    .map(|&(_, l)| l)
                    .collect(),
                container: None,
                player: false,
                midi_channel: None,
            });
        }
    }
    Ok(out)
}

/// ASCII case-insensitive split returning slices immediately after each match of `needle`.
fn split_ascii_ci<'a>(source: &'a str, needle: &str) -> Vec<&'a str> {
    let lower = source.to_ascii_lowercase();
    let pat = needle.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(&pat) {
        let after = from + rel + pat.len();
        if let Some(rest) = source.get(after..) {
            out.push(rest);
        }
        from = after;
    }
    out
}

/// Loads literal library data arrays, performance views, and native UI modules
/// referenced by a multi script from the resource container beside `path` (KT-28).
fn multi_script_data(
    source: &str,
    path: &Path,
    resources: &mut Option<crate::resources::Resources>,
) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for call in split_ascii_ci(source, "load_array(") {
        let Some((array, mode)) = call.split_once(')').and_then(|(a, _)| a.split_once(',')) else {
            continue;
        };
        let stem = array.trim().get(1..).unwrap_or_default().to_lowercase();
        if mode.trim() != "2" || stem.is_empty() || files.iter().any(|(s, _)| *s == stem) {
            continue;
        }
        if let Some(bytes) = resources
            .get_or_insert_with(|| crate::resources::Resources::open(path))
            .read(&format!("data/{stem}.nka"))
        {
            files.push((stem, bytes));
        }
    }
    let uncommented = translate::strip_ksp_comments(source);
    for call in split_ascii_ci(&uncommented, "load_performance_view(") {
        let Some(raw) = call
            .split_once(')')
            .map(|(a, _)| a.trim().trim_matches('"'))
        else {
            continue;
        };
        let Some(name) = translate::safe_relative_subpath(raw) else {
            continue;
        };
        let file = format!("{name}.nckp");
        if files.iter().any(|(s, _)| *s == file) {
            continue;
        }
        if let Some(bytes) = resources
            .get_or_insert_with(|| crate::resources::Resources::open(path))
            .read(&format!("performance_view/{file}"))
        {
            files.push((file, bytes));
        }
    }
    if let Some(entry) = split_ascii_ci(&uncommented, "load_native_ui(")
        .into_iter()
        .next()
        .and_then(|call| call.split_once(')'))
        .map(|(a, _)| a.trim().trim_matches('"').to_owned())
        .filter(|e| !e.is_empty() && !e.contains(['"', '\\']))
    {
        let res = resources.get_or_insert_with(|| crate::resources::Resources::open(path));
        for module in res.under("native_ui") {
            if !module.rsplit('.').next().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("nui") || ext.eq_ignore_ascii_case("lua")
            }) {
                continue;
            }
            if let Some(bytes) = res.read(&format!("native_ui/{module}")) {
                files.push((format!("native_ui/{module}"), bytes));
            }
        }
        files.push(("native_ui.entry".into(), entry.into_bytes()));
    }
    files
}

/// Whether `path` names a multi (`.nkm`) or an instrument bank (`.nkb`),
/// which [`load`] reads as a multi of one slot.
#[must_use]
pub fn is_multi(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nkm") || e.eq_ignore_ascii_case("nkb"))
}

/// Every program of a program list (0x36), as the chunk an `.nki` stores
/// each in: a count, then per program its program change (u16) and its
/// structured object. With why the list stopped short, when it did: the
/// programs before that are kept.
fn programs(list: &[u8]) -> (Vec<(u16, Chunk)>, Option<String>) {
    let mut out = Vec::new();
    let Some(count) = (list.get(..2))
        .and_then(|b| b.try_into().ok())
        .map(i16::from_le_bytes)
    else {
        return (out, Some("no count".into()));
    };
    let mut at = 2;
    for n in 0..count.max(0) {
        let Some(program) = (list.get(at..at + 2))
            .and_then(|b| b.try_into().ok())
            .map(u16::from_le_bytes)
        else {
            return (out, Some(format!("program {n} of {count}: truncated")));
        };
        let start = at + 2;
        let body = list.get(start..).unwrap_or_default();
        let mut reader = Cursor::new(body);
        if let Err(e) = StructuredObject::read(&mut reader) {
            return (out, Some(format!("program {n} of {count}: {e}")));
        }
        let end = start + usize::try_from(reader.position()).unwrap_or(body.len());
        out.push((
            program,
            Chunk {
                id: PROGRAM,
                data: list.get(start..end).unwrap_or_default().to_vec(),
            },
        ));
        at = end;
    }
    (out, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(name: &str, slot: usize) -> ir::Script {
        ir::Script {
            name: name.into(),
            slot,
            dialect: ir::Dialect::Ksp,
            source: String::new(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }
    }

    /// Slot `index` on `channel` with `scripts`; it sounds when `zones`.
    fn slot(index: u16, channel: u16, zones: bool, scripts: &[(&str, usize)]) -> Slot {
        let mut group = ir::Group::DEFAULT;
        if zones {
            group
                .zones
                .push(kontra_format::builder::ZoneBuilder::new(0, 1).build());
        }
        Slot {
            index,
            instrument: ir::Instrument {
                groups: vec![group],
                scripts: scripts.iter().map(|&(n, s)| script(n, s)).collect(),
                ..ir::Instrument::DEFAULT
            },
            channel,
            midi_flag: 0,
            slot_values: Vec::new(),
            output: 0,
            sounds: zones,
            uninstalled_tool: None,
            program: 0,
            bank: Vec::new(),
        }
    }

    fn chain(s: &Slot) -> Vec<(&str, usize)> {
        (s.instrument.scripts.iter())
            .map(|s| (s.name.as_str(), s.slot))
            .collect()
    }

    /// The player's scripts run first in the synth's chain, each at its own
    /// place, and the player is no slot of its own.
    #[test]
    fn a_player_runs_in_front_of_the_slot_on_its_channel() {
        let mut slots = vec![
            slot(0, 1, false, &[("arp", 0), ("chords", 2)]),
            slot(1, 1, true, &[("synth", 0)]),
        ];
        fold_players(&mut slots);
        assert_eq!(slots.len(), 1);
        assert_eq!(chain(&slots[0]), [("arp", 0), ("chords", 1), ("synth", 2)]);
        let players: Vec<bool> = slots[0]
            .instrument
            .scripts
            .iter()
            .map(|s| s.player)
            .collect();
        assert_eq!(players, [true, true, false]);
        assert_eq!(slots[0].instrument.script_places, [(0, 0), (0, 2), (1, 0)]);
    }

    /// Notes reach only slots that hear the player's channel: one on
    /// another channel keeps its chain and an omni slot hears every player.
    #[test]
    fn a_player_reaches_only_the_slots_on_its_channel() {
        let mut slots = vec![
            slot(0, 1, false, &[("arp", 0)]),
            slot(1, 3, false, &[("bass", 0)]),
            slot(2, 1, true, &[("synth", 0)]),
            slot(3, 2, true, &[("pad", 0)]),
            slot(4, 0, true, &[]),
        ];
        fold_players(&mut slots);
        let chains: Vec<_> = slots.iter().map(|s| (s.index, chain(s))).collect();
        assert_eq!(
            chains,
            [
                (2, vec![("arp", 0), ("synth", 1)]),
                (3, vec![("pad", 0)]),
                (4, vec![("arp", 0), ("bass", 1)]),
            ]
        );
    }

    /// Two players that hear each other never feed themselves or loop: a
    /// chain only feeds the scripts after it, and a player joins a sounding
    /// slot's chain once. A multi that sounds nothing is left alone.
    #[test]
    fn players_never_feed_themselves() {
        let mut slots = vec![
            slot(0, 0, false, &[("a", 0)]),
            slot(1, 0, false, &[("b", 0)]),
            slot(2, 0, true, &[]),
        ];
        fold_players(&mut slots);
        assert_eq!(slots.len(), 1);
        assert_eq!(chain(&slots[0]), [("a", 0), ("b", 1)]);
        assert_eq!(slots[0].instrument.script_places, [(0, 0), (1, 0)]);
        let mut silent = vec![
            slot(0, 0, false, &[("a", 0)]),
            slot(1, 0, false, &[("b", 0)]),
        ];
        fold_players(&mut silent);
        assert_eq!(
            silent.iter().map(chain).collect::<Vec<_>>(),
            [vec![("a", 0)], vec![("b", 0)]]
        );
    }

    /// A real multi from the libraries on this machine.
    #[test]
    #[ignore = "reads a Kontakt multi on this machine"]
    fn a_multis_slots_translate_as_instruments() {
        let Some(path) = std::env::var_os("KONTRA_MULTI") else {
            return;
        };
        let installs = std::env::var_os("KONTAKT_STOCK_EXECUTABLE").map(PathBuf::from);
        let (slots, failed) = slots(Path::new(&path), None, installs.as_slice()).unwrap();
        for s in &slots {
            let found = (s.instrument.samples.iter())
                .filter(|x| x.file.exists())
                .count();
            println!(
                "slot {}: {} groups, {} scripts, {found}/{} samples found, channel {} output {}",
                s.index + 1,
                s.instrument.groups.len(),
                s.instrument.scripts.len(),
                s.instrument.samples.len(),
                s.channel,
                s.output
            );
            assert_eq!(
                found,
                s.instrument.samples.len(),
                "slot {} lost samples",
                s.index + 1
            );
        }
        println!("failed: {failed:?}");
        assert!(!slots.is_empty());
    }

    /// Zero bytes are silence only where zero is: 16-bit PCM yes, unsigned
    /// 8-bit PCM (silence 0x80) no, so an 8-bit sample of zeros sounds.
    #[test]
    fn zero_bytes_are_silence_only_in_a_signed_encoding() {
        let dir = std::env::temp_dir().join(format!("kontra-silent-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = |bits: u16| {
            let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
            b.extend(16u32.to_le_bytes());
            b.extend(1u16.to_le_bytes()); // PCM
            b.extend(1u16.to_le_bytes()); // mono
            b.extend(48_000u32.to_le_bytes());
            b.extend((48_000u32 * u32::from(bits / 8)).to_le_bytes());
            b.extend((bits / 8).to_le_bytes());
            b.extend(bits.to_le_bytes());
            b.extend(b"data");
            b.extend(64u32.to_le_bytes());
            b.extend([0u8; 64]);
            let file = dir.join(format!("{bits}.wav"));
            std::fs::write(&file, b).unwrap();
            ir::Sample {
                name: String::new(),
                file,
                offset: 0,
                len: None,
                channels: 1,
                frames: 0,
                rate: 48_000,
                keystream: None,
                raw: None,
            }
        };
        let (sixteen, eight) = (silent_wav(&wav(16)), silent_wav(&wav(8)));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(sixteen);
        assert!(!eight);
    }

    /// `scripts_from_bank` resolves linked script files, loads literal
    /// `load_array(..., 2)` data from `Resources/data/`, and preserves MIDI CC
    /// automation links from the bank's private data (KT-28).
    #[test]
    fn scripts_from_bank_preserves_linked_source_data_and_links() {
        let dir = std::env::temp_dir().join(format!("kontra-multi-script-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Resources/scripts")).unwrap();
        std::fs::create_dir_all(dir.join("Resources/data")).unwrap();
        std::fs::write(
            dir.join("Resources/scripts/arp.txt"),
            "on init\n  declare %tbl[2]\n  load_array(%tbl, 2)\nend on\n",
        )
        .unwrap();
        std::fs::write(dir.join("Resources/data/tbl.nka"), b"%tbl\n1\n2\n").unwrap();

        // Build a v0x60 BParScript chunk with absent inline text (-1) and linked textfile "arp".
        let mut pub_data = Vec::new();
        pub_data.extend_from_slice(&(-1i32).to_le_bytes()); // text: None
        pub_data.extend_from_slice(&[0, 0, 0]); // editor_open, touched, bypass
        pub_data.extend_from_slice(&0u32.to_le_bytes()); // password_hash len
        let desc = b"MultiArp";
        pub_data.extend_from_slice(&(desc.len() as u32).to_le_bytes());
        pub_data.extend_from_slice(desc);
        let file = b"arp";
        pub_data.extend_from_slice(&(file.len() as u32).to_le_bytes());
        pub_data.extend_from_slice(file);
        pub_data.extend_from_slice(&0u32.to_le_bytes()); // persistent count

        // Wrap as unstructured StructuredObject chunk: flag(0) + version(u16) + public_data.
        let mut chunk_bytes = Vec::new();
        chunk_bytes.push(0); // unstructured
        chunk_bytes.extend_from_slice(&0x60u16.to_le_bytes());
        chunk_bytes.extend_from_slice(&pub_data);

        // Build a BAutomationObject (v0x70, kind=1 MIDI, cc=74, 0.0..1.0, pts_script_slider_0_2).
        let mut private = Vec::new();
        private.push(0);
        private.extend_from_slice(&0x70u16.to_le_bytes());
        private.extend_from_slice(&1i32.to_le_bytes()); // MIDI
        private.extend_from_slice(&[0, 0]); // flags
        private.extend_from_slice(&74u16.to_le_bytes()); // CC 74
        private.extend_from_slice(&0i32.to_le_bytes());
        private.extend_from_slice(&0.0f32.to_le_bytes());
        private.extend_from_slice(&1.0f32.to_le_bytes());
        let target = b"pts_script_slider_0_2";
        private.extend_from_slice(&(target.len() as u32).to_le_bytes());
        private.extend_from_slice(target);

        let bank = Bank(StructuredObject {
            version: 0x51,
            public_data: Vec::new(),
            private_data: private,
            children: vec![Chunk {
                id: SCRIPT,
                data: chunk_bytes,
            }],
        });
        let multi_path = dir.join("Test.nkm");
        let scripts =
            scripts_from_bank(&multi_path, &bank, &mut kontra_format::Notes::default()).unwrap();
        std::fs::remove_file(dir.join("Resources/scripts/arp.txt")).unwrap();
        let mut notes = kontra_format::Notes::default();
        assert!(
            scripts_from_bank(&multi_path, &bank, &mut notes)
                .unwrap()
                .is_empty()
        );
        let missing = notes.finish();
        assert_eq!(missing[0].kind(), ir::DiagnosticKind::Asset);
        assert!(
            missing[0].detail.contains("slot 1 (MultiArp)"),
            "{missing:?}"
        );
        let mut bank = bank;
        let mut children = std::mem::take(&mut bank.0.children);
        children.push(Chunk {
            id: 0x37,
            data: vec![0; 8],
        });
        let chunks = KontaktChunks(vec![Chunk {
            id: ni_file::kontakt::objects::KONTAKT_BANK_ID,
            data: object(&bank.0, &children),
        }]);
        let empty = instrument(&multi_path, &chunks, None, None).unwrap();
        assert!(
            empty
                .diagnostics
                .iter()
                .any(|d| d.feature == "script linked file missing"
                    && d.kind() == ir::DiagnosticKind::Asset),
            "{:?}",
            empty.diagnostics
        );
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0].name, "MultiArp");
        assert!(scripts[0].source.contains("load_array(%tbl, 2)"));
        assert_eq!(scripts[0].data.len(), 1);
        assert_eq!(scripts[0].data[0].0, "tbl");
        assert_eq!(scripts[0].data[0].1, b"%tbl\n1\n2\n");
        assert_eq!(scripts[0].links.len(), 1);
        assert_eq!(scripts[0].links[0].cc, 74);
        assert_eq!(scripts[0].links[0].control, ir::Linked::Slider(2));
    }

    /// When a script slot has both stale inline text and a linked script file in
    /// `Resources/scripts/`, the linked file takes precedence; if the linked file
    /// is missing or only a single-line stub, KONTRA falls back to inline text.
    #[test]
    fn scripts_from_bank_prefers_linked_script_over_stale_inline_and_falls_back() {
        let dir =
            std::env::temp_dir().join(format!("kontra-linked-precedence-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Resources/scripts")).unwrap();
        let linked_path = dir.join("Resources/scripts/main.txt");
        let inline_src = "on init\n  message(\"old inline\")\nend on\n";
        let linked_src = "on init\n  message(\"new file\")\nend on\n";
        std::fs::write(&linked_path, linked_src).unwrap();

        let make_bank = || {
            let mut pub_data = Vec::new();
            pub_data.extend_from_slice(&(inline_src.len() as i32).to_le_bytes());
            pub_data.extend_from_slice(inline_src.as_bytes());
            pub_data.extend_from_slice(&[0, 0, 0]); // editor_open, touched, bypass
            pub_data.extend_from_slice(&0u32.to_le_bytes()); // password_hash len
            let desc = b"Main";
            pub_data.extend_from_slice(&(desc.len() as u32).to_le_bytes());
            pub_data.extend_from_slice(desc);
            let file = b"main";
            pub_data.extend_from_slice(&(file.len() as u32).to_le_bytes());
            pub_data.extend_from_slice(file);
            pub_data.extend_from_slice(&0u32.to_le_bytes()); // persistent count

            let mut chunk_bytes = Vec::new();
            chunk_bytes.push(0); // unstructured
            chunk_bytes.extend_from_slice(&0x60u16.to_le_bytes());
            chunk_bytes.extend_from_slice(&pub_data);
            Bank(StructuredObject {
                version: 0x51,
                public_data: Vec::new(),
                private_data: Vec::new(),
                children: vec![Chunk {
                    id: SCRIPT,
                    data: chunk_bytes,
                }],
            })
        };

        let multi_path = dir.join("Test.nkm");
        let bank = make_bank();

        // 1. Linked file exists and has multi-line script -> linked wins over stale inline.
        let scripts =
            scripts_from_bank(&multi_path, &bank, &mut kontra_format::Notes::default()).unwrap();
        assert_eq!(scripts.len(), 1);
        assert!(
            scripts[0].source.contains("new file"),
            "linked file must take precedence over stale inline text, got: {}",
            scripts[0].source
        );

        // 2. Single-line stub linked file -> falls back to inline.
        std::fs::write(&linked_path, "{ stub }").unwrap();
        let scripts =
            scripts_from_bank(&multi_path, &bank, &mut kontra_format::Notes::default()).unwrap();
        assert!(
            scripts[0].source.contains("old inline"),
            "single-line linked file must fall back to inline text, got: {}",
            scripts[0].source
        );

        // 3. Missing linked file -> falls back to inline.
        std::fs::remove_file(&linked_path).unwrap();
        let scripts =
            scripts_from_bank(&multi_path, &bank, &mut kontra_format::Notes::default()).unwrap();
        assert!(
            scripts[0].source.contains("old inline"),
            "missing linked file must fall back to inline text, got: {}",
            scripts[0].source
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A structured object's bytes, as Kontakt stores one: structured flag,
    /// version, then its private, public and children areas, each counted.
    fn object(object: &StructuredObject, children: &[Chunk]) -> Vec<u8> {
        let mut kids = Vec::new();
        for child in children {
            child.write(&mut kids).unwrap();
        }
        let mut out = vec![1];
        out.extend(object.version.to_le_bytes());
        for area in [&object.private_data, &object.public_data, &kids] {
            out.extend(u32::try_from(area.len()).unwrap().to_le_bytes());
            out.extend(area.iter());
        }
        out
    }

    fn three_slots() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/three-slots.nkm")
    }

    /// An instrument bank built from the multi Kontakt 8 saved with three
    /// slots (-6, 0 and +3.5 dB; pans -50, 0 and 25 %): one program
    /// container, its program list holding the three slots' programs under
    /// program changes 0, 5 and 9, and the multi's file table.
    fn bank_stream() -> KontaktChunks {
        let path = three_slots();
        let (chunks, _, _) = container::opened(&path).unwrap();
        let Root::Bank(bank) = Root::of(&path, &chunks).unwrap() else {
            panic!("three-slots.nkm has a bank");
        };
        let list = bank.slot_list().unwrap();
        let mut taken = Vec::new();
        for index in 0..3 {
            let container = &list.slots[&index].0;
            let (programs, broken) = programs(&container.find_first(PROGRAM_LIST).unwrap().data);
            assert!(broken.is_none(), "{broken:?}");
            assert_eq!(programs.len(), 1, "slot {index} holds one program");
            taken.extend(programs.into_iter().map(|(_, chunk)| chunk));
        }
        let mut data = 3i16.to_le_bytes().to_vec();
        for (tag, program) in [0u16, 5, 9].into_iter().zip(&taken) {
            data.extend(tag.to_le_bytes());
            data.extend(&program.data);
        }
        let first = &list.slots[&0].0;
        let children: Vec<Chunk> = (first.children.iter())
            .map(|c| Chunk {
                id: c.id,
                data: if c.id == PROGRAM_LIST {
                    data.clone()
                } else {
                    c.data.clone()
                },
            })
            .collect();
        let table = chunks.find_first(FILE_TABLE).unwrap();
        KontaktChunks(vec![
            Chunk {
                id: PROGRAM_CONTAINER,
                data: object(first, &children),
            },
            Chunk {
                id: table.id,
                data: table.data.clone(),
            },
        ])
    }

    fn level(i: &ir::Instrument) -> (f32, f32) {
        ((i.output.volume_db * 10.0).round(), i.output.pan)
    }

    /// Every program of a bank's program list is translated under its
    /// program change, not just the first (`first_program` dropped 2..128).
    #[test]
    fn a_banks_program_list_keeps_every_program_under_its_program_change() {
        let stream = bank_stream();
        let multi = from_chunks(&three_slots(), &stream, None, None, None, &[]).unwrap();
        assert!(multi.failed.is_empty(), "{:?}", multi.failed);
        assert!(multi.scripts.is_empty());
        let [slot] = multi.slots.as_slice() else {
            panic!("a bank is one slot: {}", multi.slots.len());
        };
        assert_eq!((slot.index, slot.channel, slot.output), (0, 0, 0));
        assert_eq!((slot.program, level(&slot.instrument)), (0, (-60.0, -0.5)));
        let bank: Vec<_> = (slot.bank.iter()).map(|(p, i)| (*p, level(i))).collect();
        assert_eq!(bank, [(5, (0.0, 0.0)), (9, (35.0, 0.25))]);
    }

    /// A program list cut short keeps the programs before the damage and
    /// says why it stopped.
    #[test]
    fn a_truncated_program_list_keeps_what_precedes_the_damage() {
        let stream = bank_stream();
        let pc = ProgramContainer::try_from(&stream.0[0]).unwrap();
        let list = &pc.0.find_first(PROGRAM_LIST).unwrap().data;
        let (whole, _) = programs(list);
        let second_ends = 2 + (2 + whole[0].1.data.len()) + (2 + whole[1].1.data.len());
        let (kept, broken) = programs(&list[..second_ends + 5]);
        assert_eq!(kept.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [0, 5]);
        assert!(broken.is_some_and(|b| b.starts_with("program 2 of 3")));
    }

    /// An instrument bank's chunk stream (`.nkb`) loads through the format
    /// loader as its first program, the others named, rather than failing
    /// with "program: missing".
    #[test]
    fn a_bank_loads_through_the_format_loader_as_its_first_program() {
        let mut bytes = Vec::new();
        bank_stream().write(&mut bytes).unwrap();
        let path = three_slots().with_extension("nkb");
        let instrument = crate::load_chunks(&path, bytes, None).unwrap();
        assert_eq!(level(&instrument), (-60.0, -0.5));
        let named: Vec<_> = (instrument.diagnostics.iter())
            .filter(|d| d.feature == "bank program")
            .map(|d| d.detail.split(':').next().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(named, ["program change 5", "program change 9"]);
    }

    #[test]
    fn fill_missing_tool_text_arrays_populates_only_missing_mode_two_text_tables() {
        let source = "on init\n\
            load_array(!note_names, 2)\n\
            LOAD_ARRAY(!existing, 2)\n\
            load_array(%numbers, 2)\n\
            load_array(!from_disk, 1)\n\
            load_array(!note_names, 2)\n\
        end on";
        let mut data = vec![("existing".to_owned(), b"!existing\nC\nD\n".to_vec())];
        fill_missing_tool_text_arrays(source, &mut data);
        assert_eq!(data.len(), 2);
        assert_eq!(
            data[0],
            ("existing".to_owned(), b"!existing\nC\nD\n".to_vec())
        );
        assert_eq!(
            data[1],
            ("note_names".to_owned(), b"!note_names\n".to_vec())
        );
    }

    #[test]
    fn only_slot_load_skips_unrelated_slots_cleanly() {
        let (slots, failed) = slots(&three_slots(), Some(1), &[]).unwrap();
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].index, 1);
        assert_eq!(level(&slots[0].instrument), (0.0, 0.0));
    }

    #[test]
    fn fold_players_skips_uninstalled_tool_and_emits_audible_diagnostic() {
        let mut chords = slot(0, 1, false, &[("Midi Player", 0), ("Chord Naming", 1)]);
        chords.uninstalled_tool = Some("Chords 1.0".into());
        let mut synth = slot(1, 1, true, &[("GUI", 0)]);
        synth.instrument.name = "Conflux".into();
        let mut slots = vec![chords, synth];

        fold_players(&mut slots);
        assert_eq!(slots.len(), 1);
        assert_eq!(chain(&slots[0]), [("GUI", 0)]);
        assert!(slots[0].instrument.diagnostics.iter().any(|d| {
            d.impact == ir::Impact::Audible
                && d.feature == "uninstalled tool"
                && d.detail.contains("Chords 1.0")
        }));
    }

    #[test]
    fn empty_zero_slot_multi_loads_without_hard_error() {
        // Minimal Bank chunk (0x03) with an empty SlotList (0x37: 8-byte 64-slot bitmask).
        let slot_list = Chunk {
            id: 0x37,
            data: vec![0u8; 8],
        };
        let bank_obj = StructuredObject {
            version: 0x51,
            private_data: Vec::new(),
            public_data: Vec::new(),
            children: Vec::new(),
        };
        let chunks = KontaktChunks(vec![Chunk {
            id: ni_file::kontakt::objects::KONTAKT_BANK_ID,
            data: object(&bank_obj, &[slot_list]),
        }]);
        let inst = instrument(Path::new("kontakt_def.nkm"), &chunks, None, None)
            .expect("0-slot multi should load cleanly");
        assert_eq!(inst.name, "kontakt_def");
        assert!(inst.diagnostics.iter().any(|d| d.feature == "empty multi"));
    }
}
