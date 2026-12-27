//! Kontakt 2 to 4.1 instruments. They store as XML the objects Kontakt 4.2
//! writes as binary chunks: the same fields, enums and object versions
//! (`<K2_Group version="0.90">` is a group v0x90). So an instrument is
//! rewritten here as that chunk stream and read by the one translator.
//!
//! What this does not know how to rewrite is an error that names it, never
//! a guess: the instrument would sound wrong with nothing to say so.

use std::collections::HashMap;
use std::str::FromStr;

use ni_file::kontakt::Chunk;
use ni_file::kontakt::objects::{
    BFileNameRecord, BFileNameSegmentRecord, EnvelopeAhdsr, FNTableRecord, FNTableSampleRecord,
    StartCriteriaList, StartCriteriaParams,
};
use roxmltree::{Document, Node};

type R<T> = Result<T, String>;

/// Rows of a group's output routing: one per channel count.
const ROUTING_ROWS: usize = 16;
/// "No note value": the time runs free of the host's tempo.
const FREE: f32 = -1.0;

/// The chunk stream of the instrument in `xml`.
pub(crate) fn chunk_stream(xml: &str) -> R<Vec<u8>> {
    let doc = Document::parse(xml).map_err(|e| unread(&e.to_string()))?;
    let root = doc.root_element();
    let program = match root.tag_name().name() {
        "K2_Program" => root,
        "K2_Container" => {
            let programs = children(child(root, "Programs"), "K2_Program");
            let [program] = programs.as_slice() else {
                return Err(unread("not exactly one program"));
            };
            *program
        }
        other => return Err(unread(&format!("<{other}>"))),
    };
    let mut files = Files::default();
    let program = program_chunk(program, &mut files)?;
    let mut out = Vec::new();
    for chunk in [program, files.chunk()?] {
        chunk.write(&mut out).map_err(|e| unread(&e.to_string()))?;
    }
    Ok(out)
}

/// The words `legacy XML` mark the format as unsupported, not the file as
/// damaged ([`crate::Error`]).
fn unread(what: &str) -> String {
    format!("legacy XML instrument: {what} is not read")
}

// --- XML ---

fn child<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(tag))
}

fn children<'a, 'i>(node: Option<Node<'a, 'i>>, tag: &str) -> Vec<Node<'a, 'i>> {
    node.into_iter()
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name(tag))
        .collect()
}

/// The object a node holds beside its values and `skip`.
fn object<'a, 'i>(node: Node<'a, 'i>, skip: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|n| n.is_element() && !n.has_tag_name("V") && !n.has_tag_name(skip))
}

/// The values of a node, its `<V name value>` children.
struct Values<'a>(HashMap<&'a str, &'a str>);

impl<'a> Values<'a> {
    fn of(node: Option<Node<'a, '_>>) -> Self {
        Self(
            children(node, "V")
                .into_iter()
                .filter_map(|v| Some((v.attribute("name")?, v.attribute("value")?)))
                .collect(),
        )
    }

    fn text(&self, name: &str) -> &'a str {
        self.0.get(name).copied().unwrap_or_default()
    }

    /// The number `name`, `or` when the file leaves it out.
    fn num<T: FromStr>(&self, name: &str, or: T) -> R<T> {
        match self.0.get(name) {
            None => Ok(or),
            Some(v) => (v.trim().parse()).map_err(|_| unread(&format!("{name}=\"{v}\""))),
        }
    }

    fn flag(&self, name: &str, or: bool) -> R<u8> {
        self.pick(
            name,
            u8::from(or),
            &[
                ("yes", 1),
                ("no", 0),
                ("1", 1),
                ("0", 0),
                ("true", 1),
                ("false", 0),
            ],
        )
    }

    /// The stored number of the enum `name`.
    fn pick<T: Copy>(&self, name: &str, or: T, of: &[(&str, T)]) -> R<T> {
        match self.0.get(name) {
            None => Ok(or),
            Some(v) => of
                .iter()
                .find(|(n, _)| n == v)
                .map(|&(_, n)| n)
                .ok_or_else(|| unread(&format!("{name}=\"{v}\""))),
        }
    }
}

fn index(node: Node<'_, '_>) -> R<usize> {
    let at = node.attribute("index").unwrap_or_default();
    at.parse()
        .map_err(|_| unread(&format!("<{}> index \"{at}\"", node.tag_name().name())))
}

/// Refuses an object of another version than `known`: `0.90` is v0x90.
fn version(node: Node<'_, '_>, known: &str) -> R<()> {
    version_in(node, &[known])
}

fn version_in(node: Node<'_, '_>, known: &[&str]) -> R<()> {
    let v = node.attribute("version").unwrap_or_default();
    if known.contains(&v) {
        return Ok(());
    }
    let tag = node.tag_name().name();
    Err(unread(&format!("<{tag}> version \"{v}\"")))
}

// --- bytes ---

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.raw(&[v])
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }
    fn i16(&mut self, v: i16) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }
    fn i32(&mut self, v: i32) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }
    fn f32(&mut self, v: f32) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }
    fn raw(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend_from_slice(v);
        self
    }
    fn count(&mut self, n: usize) -> &mut Self {
        self.raw(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes())
    }
    /// A byte-counted string.
    fn name(&mut self, v: &str) -> &mut Self {
        self.count(v.len()).raw(v.as_bytes())
    }
    /// A UTF-16 string.
    fn wide(&mut self, v: &str) -> &mut Self {
        let units: Vec<u16> = v.encode_utf16().collect();
        self.count(units.len());
        for u in units {
            self.u16(u);
        }
        self
    }
    fn chunk(&mut self, c: &Chunk) -> &mut Self {
        self.u16(c.id).count(c.data.len()).raw(&c.data)
    }
}

/// A plain object: its version, then its fields.
fn plain(id: u16, version: u16, fields: &[u8]) -> Chunk {
    let mut out = Out::default();
    out.u8(0).u16(version).raw(fields);
    Chunk { id, data: out.0 }
}

/// A structured object's private, public and child areas.
fn structured(version: u16, private: &[u8], public: &[u8], children: &[Chunk]) -> Vec<u8> {
    let mut inner = Out::default();
    for c in children {
        inner.chunk(c);
    }
    let mut out = Out::default();
    out.u8(1).u16(version);
    for area in [private, public, &inner.0] {
        out.count(area.len()).raw(area);
    }
    out.0
}

/// A parameter array v0x10 of `N` slots: a flag for each, and its object
/// when it is filled.
fn array<const N: usize>(items: Vec<(usize, Chunk)>) -> R<Vec<u8>> {
    let mut slots: [Option<Chunk>; N] = std::array::from_fn(|_| None);
    for (at, item) in items {
        let slot = slots.get_mut(at);
        *slot.ok_or_else(|| unread(&format!("slot {at} of {N}")))? = Some(item);
    }
    let mut out = Out::default();
    out.u8(0).u16(0x10);
    for slot in &slots {
        out.u8(u8::from(slot.is_some()));
        if let Some(item) = slot {
            out.chunk(item);
        }
    }
    Ok(out.0)
}

// --- file names ---

/// The file table: the samples the zones name, and the wallpaper.
#[derive(Default)]
struct Files {
    pictures: Vec<BFileNameRecord>,
    samples: Vec<FNTableSampleRecord>,
    ids: HashMap<String, i32>,
}

impl Files {
    fn picture(&mut self, stored: &str) -> R<i32> {
        if matches!(stored, "" | "@") {
            return Ok(-1);
        }
        let id = i32::try_from(self.pictures.len()).unwrap_or(-1);
        self.pictures.push(file_name(stored)?);
        Ok(id)
    }

    fn sample(&mut self, stored: &str, timestamp: u64) -> R<i32> {
        if let Some(&id) = self.ids.get(stored) {
            return Ok(id);
        }
        let id = i32::try_from(self.samples.len()).map_err(|_| unread("the sample count"))?;
        self.samples.push(FNTableSampleRecord {
            filename: file_name(stored)?,
            timestamp,
            unknown_record: 0,
        });
        self.ids.insert(stored.to_owned(), id);
        Ok(id)
    }

    fn chunk(self) -> R<Chunk> {
        FNTableRecord {
            special_files: Vec::new(),
            samples: self.samples,
            other_files: self.pictures,
            trailing_data: Vec::new(),
        }
        .to_chunk()
        .map_err(|e| unread(&e.to_string()))
    }
}

/// Takes the `n` characters `s` starts with.
fn take<'a>(s: &mut &'a str, n: usize) -> Option<&'a str> {
    let at = s.char_indices().map(|(at, _)| at).chain([s.len()]).nth(n)?;
    let (head, rest) = s.split_at_checked(at)?;
    *s = rest;
    Some(head)
}

/// A path as XML instruments spell it: `@`, then `b` for each folder up,
/// `d` a folder by its three-digit length (`d007samples`), and `F` the file
/// by its eight-digit length and three more digits (`F00000008000note.wav`).
fn file_name(stored: &str) -> R<BFileNameRecord> {
    let parse = || {
        let mut rest = stored.strip_prefix('@')?;
        let mut segments = Vec::new();
        while !rest.is_empty() {
            let (kind, len, skip) = match take(&mut rest, 1)? {
                "b" => {
                    segments.push(BFileNameSegmentRecord {
                        kind: 3,
                        text: None,
                    });
                    continue;
                }
                "v" => (1, take(&mut rest, 3)?.parse().ok()?, 0),
                "d" => (2, take(&mut rest, 3)?.parse().ok()?, 0),
                "F" => {
                    // Legacy XML writes either `F00000008000name` or `F-0001016000name`:
                    // a 5-char signed flag/volume prefix, 3-digit filename length, and 3-digit suffix.
                    let prefix = take(&mut rest, 5)?;
                    prefix.parse::<i32>().ok()?;
                    let len = take(&mut rest, 3)?.parse().ok()?;
                    (4, len, 3)
                }
                _ => return None,
            };
            take(&mut rest, skip)?;
            let name = take(&mut rest, len)?;
            segments.push(BFileNameSegmentRecord {
                kind,
                text: Some(name.encode_utf16().collect()),
            });
        }
        Some(BFileNameRecord { segments })
    };
    parse().ok_or_else(|| unread(&format!("the file name \"{stored}\"")))
}

// --- objects ---

fn program_chunk(node: Node<'_, '_>, files: &mut Files) -> R<Chunk> {
    version(node, "0.80")?;
    let v = Values::of(child(node, "Parameters"));

    // The private fields v0xa8 keeps the CC 7 and CC 10 switch and range in.
    let mut private = Out::default();
    private
        .i32(0)
        .u8(v.flag("useStdCC_7_10", true)?)
        .u8(v.flag("useStdCC_120_123", true)?)
        .i32(v.num("cc7MaxVolume", 0)?);

    let mut public = Out::default();
    public
        .wide(node.attribute("name").unwrap_or_default())
        .raw(&v.num("numBytesSamplesTotal", 0f64)?.to_le_bytes())
        .raw(&v.num("transpose", 0i8)?.to_le_bytes())
        .f32(v.num("volume", 1.0)?)
        .f32(v.num("pan", 0.0)?)
        .f32(ratio(v.num("tune", 0.0)?))
        .u8(v.num("lowVelocity", 1)?)
        .u8(v.num("highVelocity", 127)?)
        .u8(v.num("lowKey", 0)?)
        .u8(v.num("highKey", 127)?)
        .i16(v.num("defaultKeyKeySwitch", -1)?)
        .i32(v.num("dfdChannelPreloadSize", 61440)?)
        .i32(v.num("libraryID", 0)?)
        .i32(0) // Fingerprint.
        .i32(v.num("loadingFlags", 0)?)
        .u8(v.flag("groupSolo", false)?)
        .i32(v.num("catIconIdx", 0)?)
        .wide(v.text("instrumentCredits"))
        .wide(v.text("instrumentAuthor"))
        .wide(v.text("instrumentURL"))
        .i16(v.num("instrumentCat1", 0)?)
        .i16(v.num("instrumentCat2", 0)?)
        .i16(v.num("instrumentCat3", 0)?)
        .i32(-1) // Resource container.
        .wide("")
        .wide("")
        .i32(-1)
        .i32(files.picture(v.text("wallpaperFile"))?);

    let mut chunks = Vec::new();
    for script in children(child(node, "Scripts"), "Script") {
        chunks.push(script_chunk(script)?);
    }
    let sends = child(node, "ProgramSendFX");
    let sending = !children(sends, "K2_Effect").is_empty();
    for rack in [child(node, "ProgramInsertFX"), sends] {
        chunks.push(Chunk {
            id: 0x3a,
            data: rack_bytes(rack, sending)?,
        });
    }
    chunks.push(voices_chunk(child(node, "Polyphony"))?);

    let groups = children(child(node, "Groups"), "K2_Group");
    let mut list = Out::default();
    list.count(groups.len());
    for (at, group) in groups.into_iter().enumerate() {
        // Zones name their group by its place in the list.
        if index(group)? != at {
            return Err(unread("a group list out of order"));
        }
        list.raw(&group_bytes(group, sending)?);
    }
    chunks.push(Chunk {
        id: 0x33,
        data: list.0,
    });

    let zones = children(child(node, "Zones"), "K2_Zone");
    let mut list = Out::default();
    list.count(zones.len());
    for zone in zones {
        zone_bytes(zone, files, &mut list)?;
    }
    chunks.push(Chunk {
        id: 0x34,
        data: list.0,
    });
    Ok(Chunk {
        id: 0x28,
        data: structured(0xa8, &private.0, &public.0, &chunks),
    })
}

/// XML keeps an instrument's or group's tune in octaves, as snapshots do;
/// chunks keep a ratio.
fn ratio(octaves: f32) -> f32 {
    octaves.exp2()
}

fn script_chunk(node: Node<'_, '_>) -> R<Chunk> {
    version(node, "0.50")?;
    let v = Values::of(Some(node));
    let mut out = Out::default();
    out.name(v.text("sourceText"))
        .u8(v.flag("sourceEditorOpen", false)?)
        .u8(v.flag("touchedButNotApplied", false)?)
        .u8(v.flag("bypass", false)?)
        .count(0) // Password.
        .name(v.text("description"))
        .i32(-1); // Linked file.
    let saved: Vec<String> = children(Some(node), "V")
        .into_iter()
        .filter_map(|e| {
            let name = e.attribute("name")?.strip_prefix("persistent_var_")?;
            Some(format!("{name} {}", e.attribute("value")?))
        })
        .collect();
    out.count(saved.len());
    for entry in &saved {
        out.name(entry);
    }
    Ok(plain(0x06, 0x60, &out.0))
}

fn voices_chunk(node: Option<Node<'_, '_>>) -> R<Chunk> {
    let limits = children(node, "VoiceGroup");
    if limits.len() > 1 {
        return Err(unread("a voice group besides the instrument's"));
    }
    let v = Values::of(limits.first().copied());
    let kill = [
        ("kill_any", 0),
        ("kill_oldest", 1),
        ("kill_newest", 2),
        ("kill_highest", 3),
        ("kill_lowest", 4),
    ];
    let mut out = Out::default();
    out.u8(0)
        .u16(0x60)
        .wide("<instrument>")
        .i16(v.pick("mode", 1, &kill)?)
        .u8(v.flag("preferReleased", true)?)
        .i32(v.num("maxNumVoices", 32)?)
        .i32(v.num("msFadeTime", 10)?)
        .i32(v.num("exclusionGroup", -1)?)
        .raw(&[0; 16]); // Which other voice groups follow.
    Ok(Chunk {
        id: 0x32,
        data: out.0,
    })
}

/// An effect rack. `sending`: whether the program has effects to send to;
/// without any, send levels reach nothing and are left out.
fn rack_bytes(node: Option<Node<'_, '_>>, sending: bool) -> R<Vec<u8>> {
    let mut items = Vec::new();
    for fx in children(node, "K2_Effect") {
        version(fx, "0.50")?;
        let Some(module) = object(fx, "V") else {
            continue;
        };
        match module.tag_name().name() {
            "SendLevels" if !sending => continue,
            "Compressor" => version(module, "0.70")?,
            other => return Err(unread(&format!("the effect <{other}>"))),
        }
        let m = Values::of(Some(module));
        let model = [("classic", 0), ("enhanced", 1), ("pro", 2)];
        let mut fields = Out::default();
        fields
            .i32(m.pick("model", 0, &model)?)
            .f32(m.num("threshold", 0.0)?)
            .f32(m.num("ratio", 1.0)?)
            .f32(m.num("attack", 10.0)?)
            .f32(m.num("release", 100.0)?)
            .u8(m.flag("stereoLink", true)?);
        let v = Values::of(Some(fx));
        let mut private = Out::default();
        private
            .i32(2) // A compressor.
            .u8(v.flag("routersOpen", false)?)
            .i32(v.num("classID", 0)?)
            .u8(v.flag("bypass", false)?)
            .f32(v.num("outLevel", 1.0)?)
            .f32(v.num("outLevelDry", 1.0)?)
            .i32(v.num("sendFXOutPartition", -1)?);
        let module = plain(0x19, 0x70, &fields.0);
        items.push((
            index(fx)?,
            Chunk {
                id: 0x25,
                data: structured(0x50, &private.0, &[], &[module]),
            },
        ));
    }
    array::<8>(items)
}

fn group_bytes(node: Node<'_, '_>, sending: bool) -> R<Vec<u8>> {
    version(node, "0.90")?;
    let v = Values::of(child(node, "Parameters"));

    let mut private = Out::default();
    for row in 1..=ROUTING_ROWS {
        let cells = v.text(&format!("outRouting_{row}"));
        for at in 0..row {
            // Odd channels to the left and even to the right, unless it says.
            let cell = match cells.get(at * 16..at * 16 + 16) {
                Some(hex) => u64::from_str_radix(hex, 16)
                    .map_err(|_| unread(&format!("outRouting_{row}=\"{cells}\"")))?,
                None if at % 2 == 0 => 0x04,
                None => 0x40,
            };
            private.i32(8).raw(&cell.to_le_bytes());
        }
    }
    // Editor state, then no output or channel of its own.
    private.raw(&[0, 0, 1]).raw(&[0; 12]).u8(1).i32(5).i32(-1);
    private.raw(&rack_bytes(child(node, "GroupInsertFX"), sending)?);
    private.u8(v.flag("groupPurged", false)?);
    source(child(node, "PlaybackMode"), &mut private)?;
    private.i32(1).i32(0).i32(-1); // No MIDI assignment.

    let quality = [("normal", 0), ("high", 1), ("perfect", 2)];
    let mut public = Out::default();
    public
        .wide(node.attribute("name").unwrap_or_default())
        .f32(v.num("volume", 1.0)?)
        .f32(v.num("pan", 0.0)?)
        .f32(ratio(v.num("tune", 0.0)?))
        .u8(v.flag("keyTracking", true)?)
        .u8(v.flag("reverse", false)?)
        .u8(v.flag("releaseTrigger", false)?)
        .u8(v.flag("releaseTriggerNoteMonophonic", false)?)
        .i32(v.num("rlsTrigCounter", 0)?)
        .i16(v.num("midiChannel", -1)?)
        .i32(v.num("voiceGroup", -1)?)
        .i32(v.num("fxIdxAmpSplitPoint", 6)?)
        .u8(v.flag("muted", false)?)
        .u8(v.flag("soloed", false)?)
        .i32(v.pick("interpQuality", 0, &quality)?);

    let mut internal = Vec::new();
    for m in children(child(node, "IntModulators"), "K2_IntMod") {
        internal.push((index(m)?, internal_mod(m)?));
    }
    let mut external = Vec::new();
    for m in children(child(node, "ExtModulators"), "K2_ExtMod") {
        external.push((index(m)?, external_mod(m)?));
    }
    let chunks = [
        Chunk {
            id: 0x3b,
            data: array::<16>(internal)?,
        },
        Chunk {
            id: 0x3c,
            data: array::<32>(external)?,
        },
        start_chunk(child(node, "GroupStart"))?,
    ];
    Ok(structured(0x90, &private.0, &public.0, &chunks))
}

/// How a group plays its samples, a source v0x100.
fn source(node: Option<Node<'_, '_>>, out: &mut Out) -> R<()> {
    let v = Values::of(node);
    out.u8(0)
        .u16(0x100)
        .i32(v.pick("type", 0, &[("sampler", 0), ("streaming", 3)])?)
        .f32(v.num("speed", 1.0)?)
        .u8(v.flag("legato", false)?)
        .i32(v.num("sp1200Filter", 1)?)
        .u8(v.flag("zoneLockedSpeed", false)?)
        .f32(FREE);
    Ok(())
}

fn start_chunk(node: Option<Node<'_, '_>>) -> R<Chunk> {
    let modes = [("none", 0), ("cycle_round_robin", 3), ("cycle_random", 4)];
    let joins = [("and", 0), ("and_not", 1), ("or", 2)];
    let mut list = StartCriteriaList::default();
    for (at, row) in children(node, "StartCriteria").into_iter().enumerate() {
        version(row, "0.70")?;
        if at > 3 || index(row)? != at {
            return Err(unread("a start criteria list out of order"));
        }
        let v = Values::of(Some(row));
        list.mask |= 1 << at;
        list.items.push(StartCriteriaParams {
            mode: v.pick("mode", 0, &modes)?,
            next_criteria: v.pick("nextCriteria", 0, &joins)?,
            key_min: 24,
            key_max: 24,
            controller: 1,
            cc_min: 0,
            cc_max: 64,
            // Places count from 0: a group a script adds to the cycle takes
            // place 0 and the saved ones follow from 1.
            cycle_class: v.num("cycleClass", 0)?.max(0),
            slice_zone_idx: -1,
            slice_zone_slice_idx: -1,
            sequencer_only: false,
        });
    }
    let mut data = Vec::new();
    list.write(&mut data).map_err(|e| unread(&e.to_string()))?;
    Ok(Chunk { id: 0x38, data })
}

/// What a modulator drives: each target, then each target's curve.
fn targets(node: Node<'_, '_>, out: &mut Out) -> R<()> {
    let targets = children(child(node, "Targets"), "Target");
    out.count(targets.len());
    for t in &targets {
        let v = Values::of(Some(*t));
        let param = v.text("target");
        out.name(param)
            .f32(v.num("intensity", 1.0)?)
            .i16(v.num("slotIdx", -1)?)
            .u8(v.num("flags", 16)?)
            .i16(v.num("smoothingCoef", 0)?)
            .name(v.text("name"));
        match param {
            "volume" | "pan" | "pitch" | "playPos" | "loopStart" | "loopLength" => {}
            // Which modulator it drives, by slot.
            "intensity" | "frequency" => {
                out.u8(v.num("targetObjIdx", 0)?);
            }
            _ => return Err(unread(&format!("the modulation target \"{param}\""))),
        }
        out.u8(v.flag("tableOpen", false)?);
    }
    for t in &targets {
        let Some(curve) = object(*t, "V") else {
            out.u8(0);
            continue;
        };
        if !curve.has_tag_name("ModCurve") {
            let tag = curve.tag_name().name();
            return Err(unread(&format!("the modulation curve <{tag}>")));
        }
        let v = Values::of(Some(curve));
        let points = (0..127u8)
            .take_while(|n| v.0.contains_key(format!("x{n}").as_str()))
            .fold(0, |_, n| n + 1);
        out.u8(2).u8(v.flag("curveActive", true)?).u8(points);
        for n in 0..points {
            for axis in ["x", "y", "c"] {
                out.f32(v.num(&format!("{axis}{n}"), 0.0)?);
            }
        }
    }
    Ok(())
}

fn internal_mod(node: Node<'_, '_>) -> R<Chunk> {
    version(node, "0.80")?;
    let source = object(node, "Targets").ok_or_else(|| unread("a modulator with no source"))?;
    let s = Values::of(Some(source));
    let kind = source.attribute("type").unwrap_or_default();
    let (category, chunk) = match (source.tag_name().name(), kind) {
        ("Envelope", "ahdsr") => {
            version_in(source, &["0.80", "0.90"])?;
            let envelope = EnvelopeAhdsr {
                attack_curve: s.num("atkCurving", 0.0)?,
                attack_ms: s.num("attack", 0.0)?,
                decay_ms: s.num("decay", 0.0)?,
                hold_ms: s.num("hold", 0.0)?,
                release_ms: s.num("release", 0.0)?,
                sustain: s.num("sustain", 1.0)?,
                unknown_flag: s.flag("noteOffLessMode", false)?,
                unknown_tail: FREE.to_le_bytes().repeat(4),
            };
            let envelope = envelope.to_chunk().map_err(|e| unread(&e.to_string()))?;
            // The wrapper's public word is the envelope's kind, 0 an AHDSR.
            let data = structured(0x90, &[], &[0; 4], &[envelope]);
            (2, Chunk { id: 0x07, data })
        }
        ("LFO", "triangle") => {
            version(source, "0.70")?;
            let mut out = Out::default();
            out.i32(2)
                .f32(s.num("delay", 0.0)?)
                .f32(s.num("frequency", 1.0)?)
                .f32(s.num("pulseWidth", 0.5)?)
                .f32(s.num("startPhase", 0.0)?)
                .u8(s.flag("normalizeMultiLFO", true)?)
                .f32(FREE)
                .f32(FREE);
            (1, plain(0x08, 0x70, &out.0))
        }
        (tag, _) => return Err(unread(&format!("the modulator <{tag} type=\"{kind}\">"))),
    };
    let v = Values::of(Some(node));
    let mut private = Out::default();
    targets(node, &mut private)?;
    private
        .u8(v.flag("routersOpen", false)?)
        .u8(v.flag("bypass", false)?)
        .u8(v.flag("retrigger", true)?)
        .u8(v.flag("simulateK2DFDVolModulation", false)?)
        .i32(v.num("classID", 0)?)
        .name(v.text("name"))
        .i32(category);
    Ok(Chunk {
        id: 0x0d,
        data: structured(0x80, &private.0, &[], &[chunk]),
    })
}

fn external_mod(node: Node<'_, '_>) -> R<Chunk> {
    const MIDI_CC: i32 = 4;
    version(node, "1.0")?;
    let v = Values::of(Some(node));
    let kind = v.text("type");
    if kind != "extMod" {
        return Err(unread(&format!("the modulator type \"{kind}\"")));
    }
    let sources = [
        ("pitchBend", 1),
        ("midiCC", MIDI_CC),
        ("velocity", 6),
        ("rlsTrigCounter", 8),
    ];
    let source = v.pick("source", 0, &sources)?;
    let mut private = Out::default();
    targets(node, &mut private)?;
    private.name(v.text("name")).i32(1).i32(source);
    if source == MIDI_CC {
        private.u8(v.num("ccNumber", 1)?);
    }
    private
        .i16(v.num("initialValue", -1)?)
        .u8(v.flag("bypass", false)?)
        .u8(v.flag("simulateK2EnvTimeModulation", false)?)
        .i32(v.num("classID", 0)?);
    Ok(Chunk {
        id: 0x0c,
        data: structured(0x100, &private.0, &[], &[]),
    })
}

fn zone_bytes(node: Node<'_, '_>, files: &mut Files, out: &mut Out) -> R<()> {
    version_in(node, &["0.90", "0.92"])?;
    for part in ["Loops", "ZLEs"] {
        if child(node, part).is_some_and(|n| n.first_element_child().is_some()) {
            return Err(unread(&format!("a zone's <{part}>")));
        }
    }
    let v = Values::of(child(node, "Parameters"));
    let s = Values::of(child(node, "Sample"));
    let group = node.attribute("groupIdx").unwrap_or_default();
    let group = (group.parse()).map_err(|_| unread(&format!("groupIdx \"{group}\"")))?;
    let sample = files.sample(s.text("file_ex2"), s.num("lastFileModified", 0)?)?;

    let mut public = Out::default();
    public
        .i32(v.num("sampleStart", 0)?)
        .i32(v.num("sampleEnd", 0)?)
        .i32(v.num("sampleStartModRange", -1)?)
        .i16(v.num("lowVelocity", 1)?)
        .i16(v.num("highVelocity", 127)?)
        .i16(v.num("lowKey", 0)?)
        .i16(v.num("highKey", 127)?);
    for name in ["fadeLowVelo", "fadeHighVelo", "fadeLowKey", "fadeHighKey"] {
        public.i16(v.num(name, 0)?);
    }
    public
        .i16(v.num("rootKey", 60)?)
        .f32(v.num("zoneVolume", 1.0)?)
        .f32(v.num("zonePan", 0.0)?)
        .f32(v.num("zoneTune", 1.0)?)
        .i32(sample)
        .i32(s.num("sampleDataType", 0)?)
        .i32(s.num("sampleRate", 44100)?)
        .u8(s.num("numChannels", 2)?)
        .i32(s.num("numFrames", 0)?)
        .i32(0) // Where the audio starts in its file and container, which
        .i32(0) // the sample's own reader finds.
        .i32(s.num("rootNote", 60)?)
        .f32(s.num("tuning", 1.0)?)
        .u8(0)
        .i32(0);
    out.i32(group).raw(&structured(0x92, &[], &public.0, &[]));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ni_file::kontakt::KontaktChunks;
    use ni_file::kontakt::objects::{
        BParScript, ExternalModArray32, GroupList, InternalModArray16, ModSource, Modulator,
        VoiceGroups, ZoneList,
    };

    const XML: &str = r#"<?xml version="1.0"?>
<K2_Container index="0" type="single_program" version="0.50"><Programs>
<K2_Program index="0" name="Grand" version="0.80">
<Parameters><V name="volume" value="0.5"/><V name="tune" value="0"/>
<V name="cc7MaxVolume" value="-6"/><V name="wallpaperFile" value="@bbF00000008000wall.png"/></Parameters>
<Scripts><Script index="0" version="0.50"><V name="sourceText" value="on init&#010;end on"/>
<V name="bypass" value="no"/><V name="description" value="GUI"/>
<V name="persistent_var_$VOL" value="274285"/></Script></Scripts>
<Polyphony><VoiceGroup index="0" version="0.60"><V name="mode" value="kill_oldest"/>
<V name="maxNumVoices" value="128"/></VoiceGroup></Polyphony>
<ProgramInsertFX/><ProgramSendFX/>
<Groups><K2_Group index="0" name="layers" version="0.90">
<Parameters><V name="volume" value="0.5"/><V name="groupPurged" value="yes"/>
<V name="outRouting_1" value="0000000000000004"/></Parameters>
<GroupStart><StartCriteria index="0" version="0.70"><V name="mode" value="cycle_round_robin"/>
<V name="cycleClass" value="2"/><V name="nextCriteria" value="and"/></StartCriteria></GroupStart>
<PlaybackMode version="1.0"><V name="type" value="streaming"/></PlaybackMode>
<GroupInsertFX><K2_Effect index="3" version="0.50"><V name="bypass" value="yes"/>
<Compressor version="0.70"><V name="model" value="pro"/><V name="threshold" value="-28"/></Compressor>
</K2_Effect></GroupInsertFX>
<IntModulators><K2_IntMod index="1" version="0.80"><Targets><Target index="0">
<V name="target" value="volume"/><V name="intensity" value="1"/><V name="name" value="ENV_VOLUME"/></Target></Targets>
<V name="name" value="ENV_AHDSR"/><Envelope type="ahdsr" version="0.90"><V name="release" value="352.5"/>
<V name="sustain" value="1"/><V name="noteOffLessMode" value="yes"/></Envelope></K2_IntMod></IntModulators>
<ExtModulators><K2_ExtMod index="0" version="1.0"><Targets><Target index="0">
<V name="target" value="volume"/><V name="intensity" value="0.75"/>
<ModCurve version="0.0"><V name="x0" value="0"/><V name="y0" value="0.25"/><V name="c0" value="0"/>
<V name="x1" value="1"/><V name="y1" value="1"/><V name="c1" value="0"/><V name="curveActive" value="yes"/></ModCurve>
</Target></Targets><V name="type" value="extMod"/><V name="source" value="velocity"/>
<V name="name" value="VEL_VOLUME"/></K2_ExtMod></ExtModulators>
</K2_Group></Groups>
<Zones><K2_Zone index="0" groupIdx="0" version="0.92"><Parameters>
<V name="lowVelocity" value="32"/><V name="lowKey" value="21"/><V name="highKey" value="21"/>
<V name="rootKey" value="21"/><V name="zoneTune" value="1"/></Parameters><Loops/>
<Sample><V name="file_ex2" value="@bbd009P1 playerd007samplesF00000013000layer#00a.wav"/>
<V name="numChannels" value="2"/><V name="numFrames" value="918724"/></Sample><ZLEs/></K2_Zone></Zones>
</K2_Program></Programs></K2_Container>"#;

    #[test]
    fn an_xml_instrument_reads_back_as_its_chunks() {
        let bytes = chunk_stream(XML).expect("rewritten");
        let chunks = KontaktChunks::read(std::io::Cursor::new(bytes)).expect("chunks");
        let table = chunks.filename_tables().unwrap().expect("file table");
        assert_eq!(
            table.sample_filetable.get(&0).map(String::as_str),
            Some("../../P1 player/samples/layer#00a.wav")
        );
        let program = chunks.program().unwrap().expect("program");
        let record = program.public_record().expect("public fields");
        assert_eq!((record.prefix.volume, record.prefix.tune), (0.5, 1.0));
        assert_eq!(record.terminal_filename_ref, Some(0));
        assert_eq!(
            table.other_filetable.get(&0).map(String::as_str),
            Some("../../wall.png")
        );

        let of = |id| program.0.find_first(id).expect("child");
        let script = BParScript::try_from(of(0x06)).unwrap().params().unwrap();
        assert_eq!(script.text.as_deref(), Some("on init\nend on"));
        assert_eq!(script.persistent, ["$VOL 274285"]);
        let voices = VoiceGroups::try_from(of(0x32)).unwrap();
        assert_eq!(voices.voice_limit.max_num_voices, 128);

        let groups = GroupList::try_from(of(0x33)).unwrap().groups;
        let group = groups.first().expect("group");
        let source = group.source_identity().expect("source");
        assert_eq!((source.flag, source.mode), (1, 3));
        let rack = group.insert_fx().expect("rack");
        assert!(rack.items.get(3).is_some_and(Option::is_some));
        // The group a script adds to the cycle takes place 0.
        let start = group.params().unwrap().start_criteria;
        assert_eq!(start.items.first().map(|c| c.cycle_class), Some(2));
        let mods = InternalModArray16::try_from(group.0.find_first(0x3b).unwrap())
            .and_then(|m| m.slots())
            .unwrap();
        let (slot, envelope) = mods.first().expect("envelope");
        assert_eq!(*slot, 1);
        let Modulator::Ahdsr(envelope) = envelope.params().unwrap().modulator else {
            panic!("an AHDSR");
        };
        assert_eq!((envelope.release_ms, envelope.unknown_flag), (352.5, 1));
        let mods = ExternalModArray32::try_from(group.0.find_first(0x3c).unwrap())
            .and_then(|m| m.slots())
            .unwrap();
        let velocity = mods.first().expect("velocity").1.params().unwrap();
        assert_eq!(velocity.source, ModSource::Velocity);
        assert!(velocity.targets.first().is_some_and(|t| t.shaper.is_some()));

        let zones = ZoneList::try_from(of(0x34)).unwrap();
        let zone = zones.zones().first().expect("zone").params().unwrap();
        assert_eq!((zone.low_velocity, zone.high_velocity), (32, 127));
        assert_eq!((zone.root_key, zone.num_frames), (21, 918_724));
    }

    #[test]
    fn what_is_not_rewritten_is_an_error_that_names_it() {
        let why = chunk_stream(&XML.replace("Compressor", "Leslie")).unwrap_err();
        assert!(
            why.contains("legacy XML") && why.contains("<Leslie>"),
            "{why}"
        );
        let why = chunk_stream("<K2_Bank/>").unwrap_err();
        assert!(why.contains("<K2_Bank>"), "{why}");
        assert!(file_name("@d999short").is_err());
    }

    #[test]
    fn flag_numeric_bools_v080_envelope_v090_zone_and_volume_file_ex2_parse() {
        let legacy = XML
            .replace(
                r#"<V name="groupPurged" value="yes"/>"#,
                r#"<V name="groupPurged" value="1"/><V name="releaseTriggerNoteMonophonic" value="0"/><V name="muted" value="false"/><V name="keyTracking" value="true"/>"#,
            )
            .replace(
                r#"<Envelope type="ahdsr" version="0.90">"#,
                r#"<Envelope type="ahdsr" version="0.80">"#,
            )
            .replace(
                r#"<K2_Zone index="0" groupIdx="0" version="0.92">"#,
                r#"<K2_Zone index="0" groupIdx="0" version="0.90">"#,
            );
        let bytes =
            chunk_stream(&legacy).expect("legacy XML with 0/1/true/false, env 0.80, zone 0.90");
        let chunks = KontaktChunks::read(std::io::Cursor::new(bytes)).unwrap();
        let program = chunks.program().unwrap().expect("program");
        let zones = ZoneList::try_from(program.0.find_first(0x34).expect("zones")).unwrap();
        assert_eq!(zones.zones().len(), 1);

        let rec = file_name(
            "@v000d005Usersd012amdrecordingd007Desktopd009AtmoraffeF-0001016000Atmoraffe-60.wav",
        )
        .expect("volume + negative-prefix file_ex2");
        assert_eq!(rec.segments.len(), 6);
        assert_eq!(rec.segments[0].kind, 1);
        assert_eq!(rec.segments[5].kind, 4);
        let leaf = String::from_utf16(rec.segments[5].text.as_deref().unwrap()).unwrap();
        assert_eq!(leaf, "Atmoraffe-60.wav");
    }
}
