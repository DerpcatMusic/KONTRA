//! Typed views of the config trees ([`crate::text`]): what each file says,
//! in our own types. A key no view knows is kept in [`Unknowns`] with its
//! context and line, never dropped; the translator reports them.
//!
//! Key sets come from a census of every config on the author's host (the
//! SL-Avatar files, 18 `.s20`, 86 `.sd3p`, the SD3 `Configs` members).

use crate::text::{Atom, Node, display};

/// Keys a view did not know, as (context, key, line).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unknowns(pub Vec<(String, String, u32)>);

impl Unknowns {
    fn add(&mut self, context: &str, node: &Node) {
        self.0
            .push((context.to_owned(), node.key().to_owned(), node.line));
    }
}

fn words(node: &Node) -> Vec<String> {
    node.args().iter().map(|a| a.text.clone()).collect()
}

fn flag_or_num(node: &Node) -> f64 {
    node.num(0).unwrap_or(1.0)
}

// ---------------------------------------------------------------- pad laws

/// A pad's velocity knee: its layers spread over velocities `low..=high`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Knee {
    pub low: Option<f64>,
    pub high: Option<f64>,
}

/// `leakvolume <mic> [level] …`: a mic takes the level after it, else
/// the last level given (1 before any).
fn leak_levels(args: &[Atom]) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut last = 1.0;
    let mut open = false;
    for a in args {
        match a.text.parse::<f64>() {
            Ok(level) if !a.quoted => {
                last = level;
                if open && let Some(m) = out.last_mut() {
                    m.1 = level;
                }
                open = false;
            }
            _ => {
                out.push((a.text.clone(), last));
                open = true;
            }
        }
    }
    out
}

/// The laws of one pad (F7): set by a library's `defaultpad`, its `pad`
/// entries, then the preset's; a later setting replaces an earlier one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PadLaws {
    /// Mic channels the pad sounds in (`usemic`).
    pub usemic: Option<Vec<String>>,
    /// Velocity also scales level, by this much (`velvol`, alone 1).
    pub velvol: Option<f64>,
    /// `cycle` statements in order (`S`, `NOT S L H`), each its own words:
    /// a later one sets or clears flags on what the earlier ones left.
    pub cycle: Vec<Vec<String>>,
    /// `random n`: takes of a layer step at random (default on).
    pub random: Option<bool>,
    /// `randomseed n`: initial state of the pad's draw generator (default 1).
    pub randomseed: Option<u32>,
    /// `velocitycutoff c`: velocities under it fade the level towards 1.
    pub velocitycutoff: Option<f64>,
    /// `velvolsoft n`: velocities under the softest layer lower the level
    /// exponentially (default on).
    pub velvolsoft: Option<bool>,
    /// `normalized n`: soft-law compression of the velocity gain.
    pub normalized: Option<f64>,
    /// `nohardsemi`: layer borrowing does not reach the hard layer.
    pub nohardsemi: Option<bool>,
    /// Mic modes: the pad's own mics, the left side of a stereo pair, a
    /// polarity flip, a muted mic.
    pub closemic: Option<Vec<String>>,
    pub stereomic: Option<Vec<String>>,
    pub phasemic: Option<Vec<String>>,
    pub mutemic: Option<Vec<String>>,
    /// Seconds an ambience mic's fade runs past `fadetime`.
    pub fadexambient: Option<f64>,
    /// `faderelaxtime r`: a fade lasts at most `r·ln 10¹⁰` seconds.
    pub faderelaxtime: Option<f64>,
    /// Round robins cycle in turn rather than at random.
    pub alternate: Option<bool>,
    /// Takes kept per layer in the soft, main and hard regions
    /// (`laylim 6 4 6`); negative: no cap.
    pub laylim: Option<Vec<i32>>,
    pub semimax: Option<f64>,
    pub maxpoly: Option<u16>,
    pub fade: Option<f64>,
    pub fadetime: Option<f64>,
    pub fadestart: Option<f64>,
    pub faderatio: Option<f64>,
    /// Pad level, linear (`pvolume`).
    pub pvolume: Option<f64>,
    /// Pitch as a playback ratio (`pitch 0.94`).
    pub pitch: Option<f64>,
    /// Per-mic bleed levels, linear (`leakvolume Oh 0.39 AmbNear 0.58`).
    pub leakvolume: Vec<(String, f64)>,
    /// The velocity knee (`velocityknee L 20`, `velocityknee H 127`).
    pub velocityknee: Option<Knee>,
    /// Moves the knee (`softlev 1.5`); 1 leaves it.
    pub softlev: Option<f64>,
    /// Velocity curve breakpoints (`curve { i x y }`), 0..=1 each.
    pub curve: Option<Vec<(f64, f64)>>,
    /// Flags are `None` until a setting names them, so a later `0` clears
    /// an earlier `1`.
    pub blocknoteoff: Option<bool>,
    pub sendnoteoff: Option<bool>,
    /// A control pad: it makes no sound of its own.
    pub nosound: Option<bool>,
    /// The pad played when this one has no takes in the chosen drum.
    pub substitute: Option<String>,
    /// The pad whose takes this one plays (`soundsource`).
    pub soundsource: Option<String>,
    /// Laws we read but do not carry yet, by key, for diagnostics.
    pub uncarried: Vec<Node>,
}

/// Pad keys we know but do not carry (census of every padconf and preset).
const PAD_UNCARRIED: &[&str] = &[
    "aftertoucher",
    "aftertouchrelay",
    "autoattack",
    "autoattackctrl",
    "autoattacklevel",
    "autoattacktime",
    "blocksounds",
    "fadeonset",
    "futurehit",
    "futureimmediate",
    "futureveltempo",
    "gather",
    "gatheroffset",
    "key",
    "lo",
    "loadpitch",
    "maxslope",
    "pitchtype",
    "velrange",
    "veltrafooff",
    "xtrafade",
];

impl PadLaws {
    /// Applies the entries of a pad block. `name` entries are skipped.
    pub fn apply(&mut self, nodes: &[Node], context: &str, unknown: &mut Unknowns) {
        for n in nodes {
            self.apply_one(n, context, unknown);
        }
    }

    fn apply_one(&mut self, n: &Node, context: &str, unknown: &mut Unknowns) {
        match n.key() {
            "name" => {}
            "usemic" => self.usemic = Some(words(n)),
            "velvol" => self.velvol = Some(flag_or_num(n)),
            "cycle" => self.cycle.push(words(n)),
            "random" => self.random = Some(flag_or_num(n) != 0.0),
            "randomseed" => self.randomseed = n.num(0).map(|v| v as u32),
            "velocitycutoff" => self.velocitycutoff = n.num(0).filter(|c| *c > 1.0),
            "velvolsoft" => self.velvolsoft = Some(flag_or_num(n) != 0.0),
            "normalized" => self.normalized = Some(flag_or_num(n)),
            "nohardsemi" => self.nohardsemi = Some(flag_or_num(n) != 0.0),
            "closemic" => self.closemic = Some(words(n)),
            "stereomic" => self.stereomic = Some(words(n)),
            "phasemic" => self.phasemic = Some(words(n)),
            "mutemic" => self.mutemic = Some(words(n)),
            "fadexambient" => self.fadexambient = n.num(0),
            "faderelaxtime" => self.faderelaxtime = n.num(0),
            "alternate" => self.alternate = Some(n.num(0).is_none_or(|v| v != 0.0)),
            "laylim" => {
                self.laylim = Some(
                    n.args()
                        .iter()
                        .filter_map(|a| a.text.parse().ok())
                        .collect(),
                );
            }
            "semimax" => self.semimax = n.num(0),
            "maxpoly" => self.maxpoly = n.num(0).map(|v| v.clamp(0.0, 4096.0) as u16),
            "fade" => self.fade = Some(flag_or_num(n)),
            "fadetime" => self.fadetime = n.num(0),
            "fadestart" => self.fadestart = n.num(0),
            "faderatio" => self.faderatio = n.num(0),
            "pvolume" => self.pvolume = n.num(0),
            "pitch" => self.pitch = n.num(0),
            "leakvolume" | "leakvol" => merge_leaks(&mut self.leakvolume, &leak_levels(n.args())),
            "velocityknee" => {
                let mut knee = self.velocityknee.unwrap_or_default();
                for pair in n.args().chunks(2) {
                    let value = pair.get(1).and_then(|a| a.text.parse().ok());
                    match pair.first().map(|a| a.text.as_str()) {
                        Some("L" | "l") => knee.low = value.or(knee.low),
                        Some("H" | "h") => knee.high = value.or(knee.high),
                        _ => {}
                    }
                }
                self.velocityknee = Some(knee);
            }
            "softlev" => self.softlev = n.num(0),
            "curve" => {
                self.curve = Some(
                    n.children()
                        .iter()
                        .filter_map(|p| Some((p.num(0)?, p.num(1)?)))
                        .collect(),
                );
            }
            "blocknoteoff" => self.blocknoteoff = Some(flag_or_num(n) != 0.0),
            "sendnoteoff" => self.sendnoteoff = Some(flag_or_num(n) != 0.0),
            "nosound" => self.nosound = Some(flag_or_num(n) != 0.0),
            "substitute" => self.substitute = n.arg(0).map(str::to_owned),
            "soundsource" => self.soundsource = n.arg(0).map(str::to_owned),
            k if PAD_UNCARRIED.contains(&k) => {
                self.uncarried.retain(|u| u.key() != k);
                self.uncarried.push(n.clone());
            }
            _ => unknown.add(context, n),
        }
    }
}

// ---------------------------------------------------------------- Name, micconf

/// The library's `Name` file: its title and the id presets name it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryName {
    pub title: String,
    /// `SL-AVATAR`: what a preset's `soundlib` names.
    pub id: String,
}

/// Reads `Name`: its first entry is `"title" ID`.
#[must_use]
pub fn library_name(nodes: &[Node]) -> Option<LibraryName> {
    let first = nodes.first()?;
    Some(LibraryName {
        title: first.key().to_owned(),
        id: first.arg(0)?.to_owned(),
    })
}

/// One mic channel (`micconf`).
#[derive(Clone, Debug, PartialEq)]
pub struct Mic {
    pub name: String,
    pub mixname: Option<String>,
    /// 0 left, 0.5 centre, 1 right.
    pub pan: f64,
    /// Linear.
    pub volume: f64,
    pub nobleed: bool,
    /// An ambience mic (`ambientoffset`): fades run longer in it.
    pub ambient: bool,
}

const MIC_COSMETIC: &[&str] = &["always", "bleedcontrol", "bouncename", "route", "track"];

/// Reads `micconf`.
#[must_use]
pub fn mics(nodes: &[Node], unknown: &mut Unknowns) -> Vec<Mic> {
    nodes
        .iter()
        .filter(|n| n.key() == "mic")
        .filter_map(|m| {
            let mut mic = Mic {
                name: m.child("name")?.arg(0)?.to_owned(),
                mixname: None,
                pan: 0.5,
                volume: 1.0,
                nobleed: false,
                ambient: false,
            };
            for c in m.children() {
                match c.key() {
                    "name" => {}
                    "mixname" => mic.mixname = c.arg(0).map(str::to_owned),
                    "pan" => mic.pan = c.num(0).unwrap_or(0.5),
                    "volume" => mic.volume = c.num(0).unwrap_or(1.0),
                    "nobleed" => mic.nobleed = flag_or_num(c) != 0.0,
                    "ambientoffset" => mic.ambient = true,
                    k if MIC_COSMETIC.contains(&k) => {}
                    _ => unknown.add("micconf.mic", c),
                }
            }
            Some(mic)
        })
        .collect()
}

// ---------------------------------------------------------------- uberconf

/// One drum a position can hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrumDef {
    /// What kits name it by (`1822GMS`).
    pub code: String,
    /// What its takes are named by (`KD01`, or `RI01_01` in an `ANY` position).
    pub id: String,
    pub title: String,
    pub flags: Vec<String>,
}

/// One pad (articulation) of a position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadDef {
    pub name: String,
    /// The articulation takes are named by (`FH_R`); `None` for a control
    /// pad (`none`).
    pub art: Option<String>,
    pub title: Option<String>,
    /// A tool that replaces the kit's for this pad (`tool PL`).
    pub tool: Option<String>,
    pub flags: Vec<String>,
}

/// A kit position (`Kick 01 { … }`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub name: String,
    /// `01`, or `ANY` when each drum's id carries its own number.
    pub number: String,
    pub description: Option<String>,
    /// Close mics.
    pub close: Vec<String>,
    /// Played with the kit's kick tool rather than its sticks.
    pub kicktool: bool,
    /// A tool that replaces the kit's for every pad.
    pub tool: Option<String>,
    pub drums: Vec<DrumDef>,
    pub pads: Vec<PadDef>,
}

/// A kit the library ships (`drumsets`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KitDef {
    pub name: String,
    pub sticks: Option<String>,
    pub kicktool: Option<String>,
    /// (position, drum code).
    pub drums: Vec<(String, String)>,
}

/// `uberconf`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uber {
    /// (name, tool code): `Drumsticks DS`.
    pub sticks: Vec<(String, String)>,
    pub kicktools: Vec<(String, String)>,
    /// (name, padconf file).
    pub padconfigs: Vec<(String, String)>,
    pub positions: Vec<Position>,
    pub kits: Vec<KitDef>,
}

const UBER_COSMETIC: &[&str] = &[
    "autofix",
    "forcedrumkit",
    "forcedrumload",
    "nocaching",
    "products",
];
const POSITION_FLAGS: &[&str] = &["crsensitive", "rigid"];

fn pairs(node: &Node) -> Vec<(String, String)> {
    node.children()
        .iter()
        .filter_map(|n| Some((n.key().to_owned(), n.arg(0)?.to_owned())))
        .collect()
}

/// Reads `uberconf`.
#[must_use]
pub fn uber(nodes: &[Node], unknown: &mut Unknowns) -> Uber {
    let mut u = Uber::default();
    for n in nodes {
        match n.key() {
            "sticks" => u.sticks = pairs(n),
            "kicktools" => u.kicktools = pairs(n),
            "padconfigs" => u.padconfigs = pairs(n),
            "positions" => {
                u.positions = n
                    .children()
                    .iter()
                    .filter(|p| p.block.is_some())
                    .map(|p| position(p, unknown))
                    .collect();
            }
            "drumsets" => u.kits = n.children().iter().map(|k| kit_def(k, unknown)).collect(),
            k if UBER_COSMETIC.contains(&k) => {}
            _ => unknown.add("uberconf", n),
        }
    }
    u
}

fn position(p: &Node, unknown: &mut Unknowns) -> Position {
    let mut out = Position {
        name: p.key().to_owned(),
        number: p.arg(0).unwrap_or("ANY").to_owned(),
        description: None,
        close: Vec::new(),
        kicktool: false,
        tool: None,
        drums: Vec::new(),
        pads: Vec::new(),
    };
    for c in p.children() {
        match c.key() {
            "description" => out.description = c.arg(0).map(str::to_owned),
            "close" => out.close.extend(words(c)),
            "kicktool" => out.kicktool = true,
            "tool" => out.tool = c.arg(0).map(str::to_owned),
            "pads" => out.pads = c.children().iter().map(pad_def).collect(),
            k if POSITION_FLAGS.contains(&k) => {}
            _ if c.args().len() >= 2 && c.block.is_none() => out.drums.push(DrumDef {
                code: c.key().to_owned(),
                id: c.arg(0).unwrap_or_default().to_owned(),
                title: display(c.arg(1).unwrap_or_default()),
                flags: c
                    .args()
                    .get(2..)
                    .unwrap_or_default()
                    .iter()
                    .map(|a| a.text.clone())
                    .collect(),
            }),
            _ => unknown.add(&format!("uberconf.position {}", out.name), c),
        }
    }
    out
}

fn pad_def(n: &Node) -> PadDef {
    let rest: Vec<&Atom> = n.args().iter().skip(2).collect();
    let tool = rest
        .iter()
        .position(|a| a.text == "tool")
        .and_then(|i| rest.get(i + 1))
        .map(|a| a.text.clone());
    PadDef {
        name: n.key().to_owned(),
        art: n.arg(0).filter(|a| *a != "none").map(str::to_owned),
        title: n.arg(1).map(display),
        tool,
        flags: rest.iter().map(|a| a.text.clone()).collect(),
    }
}

fn kit_def(k: &Node, unknown: &mut Unknowns) -> KitDef {
    let mut kit = KitDef {
        name: k.key().to_owned(),
        ..KitDef::default()
    };
    if let Some(drums) = k.child("drums") {
        kit_drums(drums.children(), &mut kit, "uberconf.drumsets", unknown);
    }
    kit
}

/// Reads a `drums` block (a kit in `uberconf` or a `.s20`).
fn kit_drums(nodes: &[Node], kit: &mut KitDef, context: &str, unknown: &mut Unknowns) {
    for d in nodes {
        match d.key() {
            "sticks" => kit.sticks = d.arg(0).map(str::to_owned),
            "kicktool" => kit.kicktool = d.arg(0).map(str::to_owned),
            "crmat" => {}
            _ if d.args().len() == 1 => {
                if let Some(code) = d.arg(0).filter(|c| !c.is_empty()) {
                    kit.drums.push((d.key().to_owned(), code.to_owned()));
                }
            }
            _ => unknown.add(context, d),
        }
    }
}

// ---------------------------------------------------------------- padconf

/// A choke or control group (`group MUTE name { … }`).
#[derive(Clone, Debug, PartialEq)]
pub struct PadGroup {
    /// `MUTE`, `RELEASER`, `TRANSMUTE`, `DISTRIBUTION`, `MAP`, …; `None`
    /// for a plain group.
    pub kind: Option<String>,
    pub name: String,
    /// Pads or groups.
    pub members: Vec<String>,
    /// Controller thresholds of a `MAP` group.
    pub maps: Vec<f64>,
    /// Seconds.
    pub fade: Option<f64>,
    pub crossfade: Option<f64>,
    /// Other entries, kept for diagnostics.
    pub other: Vec<Node>,
}

/// A library's pad configuration (`GM-padconf`, `padconf`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PadConf {
    pub mastervolume: Option<f64>,
    pub samplerate: Option<f64>,
    pub default: PadLaws,
    /// Per pad, in file order; a pad named twice merges.
    pub pads: Vec<(String, PadLaws)>,
    /// (pad, internal notes).
    pub aliases: Vec<(String, Vec<u16>)>,
    pub groups: Vec<PadGroup>,
}

impl PadConf {
    /// The laws of `pad`: the default's, then its own.
    #[must_use]
    pub fn laws(&self, pad: &str) -> PadLaws {
        let mut out = self.default.clone();
        if let Some((_, own)) = self.pads.iter().find(|(n, _)| n == pad) {
            overlay(&mut out, own);
        }
        out
    }
}

/// `over`'s levels replace `base`'s mic by mic; other mics keep theirs.
fn merge_leaks(base: &mut Vec<(String, f64)>, over: &[(String, f64)]) {
    for (mic, level) in over {
        match base.iter_mut().find(|(m, _)| m == mic) {
            Some(b) => b.1 = *level,
            None => base.push((mic.clone(), *level)),
        }
    }
}

/// `over`'s settings replace `base`'s where `over` sets them, field by
/// field: a knee's two ends and each mic's bleed level on their own.
pub fn overlay(base: &mut PadLaws, over: &PadLaws) {
    macro_rules! take {
        ($($f:ident),*) => {$(if over.$f.is_some() { base.$f.clone_from(&over.$f); })*};
    }
    take!(
        nohardsemi,
        blocknoteoff,
        sendnoteoff,
        nosound,
        usemic,
        velvol,
        random,
        randomseed,
        velocitycutoff,
        velvolsoft,
        normalized,
        closemic,
        stereomic,
        phasemic,
        mutemic,
        fadexambient,
        faderelaxtime,
        alternate,
        laylim,
        semimax,
        maxpoly,
        fade,
        fadetime,
        fadestart,
        faderatio,
        pvolume,
        pitch,
        softlev,
        curve,
        substitute,
        soundsource
    );
    if let Some(k) = over.velocityknee {
        let b = base.velocityknee.get_or_insert_default();
        b.low = k.low.or(b.low);
        b.high = k.high.or(b.high);
    }
    merge_leaks(&mut base.leakvolume, &over.leakvolume);
    base.cycle.extend(over.cycle.iter().cloned());
    for u in &over.uncarried {
        base.uncarried.retain(|b| b.key() != u.key());
        base.uncarried.push(u.clone());
    }
}

const PADCONF_COSMETIC: &[&str] = &["pack", "padconfversion"];

/// Reads a padconf.
#[must_use]
pub fn padconf(nodes: &[Node], unknown: &mut Unknowns) -> PadConf {
    let mut pc = PadConf::default();
    for n in nodes {
        match n.key() {
            "mastervolume" => pc.mastervolume = n.num(0),
            "samplerate" => pc.samplerate = n.num(0),
            "defaultpad" => pc
                .default
                .apply(n.children(), "padconf.defaultpad", unknown),
            "pad" => {
                let Some(name) = n.arg(0).or_else(|| n.child("name").and_then(|c| c.arg(0))) else {
                    unknown.add("padconf.pad without name", n);
                    continue;
                };
                let context = format!("padconf.pad {name}");
                match pc.pads.iter_mut().find(|(p, _)| p == name) {
                    Some((_, laws)) => laws.apply(n.children(), &context, unknown),
                    None => {
                        let mut laws = PadLaws::default();
                        laws.apply(n.children(), &context, unknown);
                        pc.pads.push((name.to_owned(), laws));
                    }
                }
            }
            "alias" => {
                if let Some(pad) = n.arg(0) {
                    let notes = n.args().iter().skip(1).filter_map(|a| a.text.parse().ok());
                    match pc.aliases.iter_mut().find(|(p, _)| p == pad) {
                        Some((_, all)) => all.extend(notes),
                        None => pc.aliases.push((pad.to_owned(), notes.collect())),
                    }
                }
            }
            "group" => pc.groups.push(pad_group(n)),
            k if PADCONF_COSMETIC.contains(&k) => {}
            _ => unknown.add("padconf", n),
        }
    }
    pc
}

fn pad_group(n: &Node) -> PadGroup {
    let (kind, name) = match n.args() {
        [kind, name, ..] => (Some(kind.text.clone()), name.text.clone()),
        [name] => (None, name.text.clone()),
        [] => (None, String::new()),
    };
    let mut g = PadGroup {
        kind,
        name,
        members: Vec::new(),
        maps: Vec::new(),
        fade: None,
        crossfade: None,
        other: Vec::new(),
    };
    for c in n.children() {
        match c.key() {
            "member" => g.members.extend(c.arg(0).map(str::to_owned)),
            "map" => g.maps.extend(c.num(0)),
            "fade" => g.fade = c.num(0),
            "crossfade" => g.crossfade = c.num(0),
            _ => g.other.push(c.clone()),
        }
    }
    g
}

// ---------------------------------------------------------------- instrumentgroups

/// A named kit piece and the notes it answers (`instrumentgroups`, F11).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstGroup {
    pub name: String,
    pub prio: Option<i32>,
    pub mainkey: Option<u16>,
    pub notes: Vec<u16>,
    pub subs: Vec<InstGroup>,
}

/// Reads `instrumentgroups`: `name "x"` / `subname "y"` entries with blocks.
#[must_use]
pub fn instrument_groups(nodes: &[Node], unknown: &mut Unknowns) -> Vec<InstGroup> {
    let mut groups = Vec::new();
    for n in nodes {
        if matches!(n.key(), "name" | "subname") && n.block.is_some() {
            groups.push(inst_group(n, unknown));
        } else {
            // Anything else at the top level (e.g. a grading block) is reported, never dropped.
            unknown.add("instrumentgroups", n);
        }
    }
    groups
}

fn inst_group(n: &Node, unknown: &mut Unknowns) -> InstGroup {
    let mut g = InstGroup {
        name: n.arg(0).unwrap_or_default().to_owned(),
        ..InstGroup::default()
    };
    for c in n.children() {
        match c.key() {
            "prio" => g.prio = c.num(0).map(|v| v as i32),
            "mainkey" => g.mainkey = c.num(0).map(|v| v as u16),
            "note" => g.notes.extend(c.num(0).map(|v| v as u16)),
            "subname" => g.subs.push(inst_group(c, unknown)),
            _ => unknown.add("instrumentgroups", c),
        }
    }
    g
}

// ---------------------------------------------------------------- presets

/// Which mic channels a position sounds in (`usage`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// `ALL NOT …`: every mic but `mics`.
    pub all_but: bool,
    pub mics: Vec<String>,
}

impl Usage {
    /// Whether `mic` is used.
    #[must_use]
    pub fn uses(&self, mic: &str) -> bool {
        self.uses_any(&[mic])
    }

    /// Whether a channel known by any of `names` (a stereo pair's two
    /// sides) is used: named in a list, or no side named after `ALL NOT`.
    #[must_use]
    pub fn uses_any(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.mics.iter().any(|m| m == n)) != self.all_but
    }
}

/// What drives an internal note (`midi { n 36 36 34 35 }`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteIn {
    Note(u16),
    /// `CCn`.
    Controller(u8),
}

/// One insert of a mixer channel (`effect <slot> { effect <id> … }`).
#[derive(Clone, Debug, PartialEq)]
pub struct EffectSlot {
    pub slot: u32,
    /// The effect type.
    pub id: u32,
    pub active: bool,
    /// (parameter index, value 0..=1).
    pub params: Vec<(u32, f64)>,
    pub other: Vec<Node>,
}

/// Where a channel plays (B17).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// `route output n`: hardware output `n` (−1 nowhere).
    Output(i32),
    /// `route buss n`: mixer bus `n`.
    Buss(u32),
    /// `route n` / `track n`: a raw target, buses numbered after the
    /// outputs (SD2 projects: 16 outputs, so `16 + n` is bus `n`).
    Raw(i32),
}

impl Route {
    /// Outputs a raw target counts before the buses.
    pub const OUTPUTS: i32 = 16;

    /// The bus it names, if any.
    #[must_use]
    pub fn buss(self) -> Option<u32> {
        match self {
            Self::Buss(n) => Some(n),
            Self::Raw(n) => u32::try_from(n - Self::OUTPUTS).ok(),
            Self::Output(_) => None,
        }
    }

    /// The hardware output it names, if any (−1 nowhere).
    #[must_use]
    pub fn output(self) -> Option<i32> {
        match self {
            Self::Output(n) => Some(n),
            Self::Raw(n) if n < Self::OUTPUTS => Some(n),
            Self::Raw(_) | Self::Buss(_) => None,
        }
    }
}

/// Send slots per bank: one per SD bus pair.
pub const SEND_PAIRS: u32 = 32;

/// A channel's send (`send n [count] { active pan volume pre|post }`).
///
/// A channel has two banks of [`SEND_PAIRS`] sends, one slot per bus pair
/// in each. A file lists the first bank's first `count` slots (16 when the
/// line gives none) as `0..count`, and every later number names the second
/// bank: `send 22` in a 16-slot file is the second bank's pair 6 `[ref]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Send {
    /// The bus pair it feeds: buses `2n` and `2n + 1`.
    pub pair: u32,
    /// In the second bank (the channel's bleed sends).
    pub second: bool,
    pub active: bool,
    pub blocked: bool,
    /// 0 the pair's left bus, 1 its right.
    pub pan: f64,
    /// Linear.
    pub volume: f64,
    pub pre_fader: bool,
}

/// The send-table slot `send n [count]` names, `None` past the table.
fn send_slot(n: u32, count: Option<u32>) -> Option<u32> {
    let count = count.filter(|c| *c > 0).unwrap_or(16);
    let slot = if count < SEND_PAIRS && n >= count {
        n + (SEND_PAIRS - count)
    } else {
        n
    };
    (slot < 2 * SEND_PAIRS).then_some(slot)
}

fn send(n: &Node) -> Option<Send> {
    let index = u32::try_from(n.num(0)? as i64).ok()?;
    let count = n.num(1).and_then(|c| u32::try_from(c as i64).ok());
    let slot = send_slot(index, count)?;
    let mut out = Send {
        pair: slot % SEND_PAIRS,
        second: slot >= SEND_PAIRS,
        active: true,
        blocked: false,
        pan: 0.5,
        volume: 1.0,
        pre_fader: false,
    };
    for c in n.children() {
        let on = || c.num(0).is_none_or(|v| v != 0.0);
        match c.key() {
            "active" => out.active = on(),
            "blocked" => out.blocked = on(),
            "pan" => out.pan = c.num(0).unwrap_or(0.5),
            "volume" => out.volume = c.num(0).unwrap_or(1.0),
            "pre" => out.pre_fader = on(),
            "post" => out.pre_fader = false,
            _ => {}
        }
    }
    Some(out)
}

fn route(n: &Node) -> Option<Route> {
    match n.arg(0) {
        Some("buss") => Some(Route::Buss(u32::try_from(n.num(1)? as i64).ok()?)),
        Some("output") => Some(Route::Output(n.num(1)? as i32)),
        _ => n.num(0).map(|v| Route::Raw(v as i32)),
    }
}

/// A mixer channel, bus or output.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    /// 0 left, 0.5 centre, 1 right.
    pub pan: f64,
    /// Linear.
    pub volume: f64,
    pub phasereverse: bool,
    pub mute: bool,
    pub solo: bool,
    pub nobleed: bool,
    /// Bleed level, linear.
    pub leakvol: f64,
    /// Per-channel fade modifier: negative adds `-xtrafade` seconds to fades;
    /// positive fades every hit from start to silence over `xtrafade` of its
    /// pitched sample length.
    pub xtrafade: f64,
    /// Where it plays.
    pub route: Option<Route>,
    pub effects: Vec<EffectSlot>,
    /// `send n { … }`: taps onto bus pair `n`.
    pub sends: Vec<Send>,
    /// Sends, sidechains and other entries, kept for diagnostics.
    pub other: Vec<Node>,
}

/// `mixer`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mixer {
    /// Mic channels by name.
    pub channels: Vec<Channel>,
    pub busses: Vec<(u32, Channel)>,
    pub outputs: Vec<(u32, Channel)>,
}

/// One drum box of an SD3 preset (`instbox N { xpad 0 LIB { pos … } drum … pads … }`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstBox {
    pub position: String,
    /// The drum id (`SD64`) and the tool name (`Drumsticks`).
    pub drum: Option<(String, String)>,
    pub laylims: Vec<(String, Vec<i32>)>,
    pub pads: Vec<(String, PadLaws)>,
    pub aliases: Vec<(String, Vec<u16>)>,
}

/// A `.s20` project or `.sd3p` preset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preset {
    /// The library it plays (`SL-AVATAR`).
    pub soundlib: String,
    pub mastervol: Option<f64>,
    /// `.s20`: per position.
    pub laylims: Vec<(String, Vec<i32>)>,
    /// `.s20`: the kit.
    pub kit: KitDef,
    /// `.s20`: per pad laws, then `padsound`'s.
    pub pads: Vec<(String, PadLaws)>,
    pub usage: Vec<(String, Usage)>,
    /// `.s20`: per position, its pads' bleed levels per mic
    /// (`bleed { "Hats" { leakvolume "Oh" 0.05 } }`), under each pad's own.
    pub bleed: Vec<(String, Vec<(String, f64)>)>,
    /// (internal note, what plays it).
    pub midi: Vec<(u16, Vec<NoteIn>)>,
    pub mixer: Mixer,
    /// `.sd3p`: the drums.
    pub boxes: Vec<InstBox>,
}

/// Top-level `.sd3p` entries that hold song, groove and UI state, not sound.
const PRESET_COSMETIC: &[&str] = &[
    "BoxStatePreset",
    "ClearTracksFirst",
    "Drumtracker",
    "EdrumPreset",
    "MetronomeSettings",
    "MidiInChannel",
    "MidiMonitor",
    "MidiMonitorInternal",
    "MidiOutEnabled",
    "PlugVersion",
    "STMetronomeOn",
    "SetCurrentSongTrack",
    "SongCreator",
    "SongTrack",
    "SyncToHost",
    "editorVars",
    "mixerState",
    "sqlMidiProvider",
    "sqlSoundProvider",
    "version",
];

/// Reads a `.s20` or `.sd3p` (whose sound lives in a `SAMPLER` block).
#[must_use]
pub fn preset(nodes: &[Node], unknown: &mut Unknowns) -> Preset {
    let mut p = Preset::default();
    preset_into(nodes, &mut p, unknown);
    p
}

fn preset_into(nodes: &[Node], p: &mut Preset, unknown: &mut Unknowns) {
    for n in nodes {
        match n.key() {
            "SAMPLER" => preset_into(n.children(), p, unknown),
            "HQ" => {
                for c in n.children() {
                    match c.key() {
                        "soundlib" => p.soundlib = c.arg(0).unwrap_or_default().to_owned(),
                        "mastervol" => p.mastervol = c.num(0),
                        "enginevol" | "mastervol2" => {}
                        _ => unknown.add("preset.HQ", c),
                    }
                }
            }
            "laylims" => p.laylims = laylims(n),
            "drums" => kit_drums(n.children(), &mut p.kit, "preset.drums", unknown),
            "pads" | "padsound" => {
                for pad in n.children() {
                    let name = pad.arg(0).unwrap_or_default().to_owned();
                    let mut laws = PadLaws::default();
                    laws.apply(pad.children(), &format!("preset.pad {name}"), unknown);
                    match p.pads.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, base)) => overlay(base, &laws),
                        None => p.pads.push((name, laws)),
                    }
                }
            }
            "usage" => {
                p.usage = n
                    .children()
                    .iter()
                    .map(|u| {
                        let all_but = u.arg(0) == Some("ALL");
                        let skip = if all_but { 2 } else { 0 };
                        let mics = u.args().iter().skip(skip).map(|a| a.text.clone()).collect();
                        (u.key().to_owned(), Usage { all_but, mics })
                    })
                    .collect();
            }
            "midi" => {
                p.midi = n
                    .children()
                    .iter()
                    .filter_map(|m| {
                        let internal = m.num(0)? as u16;
                        let ins = m
                            .args()
                            .iter()
                            .skip(1)
                            .filter_map(|a| match a.text.strip_prefix("CC") {
                                Some(cc) => cc.parse().ok().map(NoteIn::Controller),
                                None => a.text.parse().ok().map(NoteIn::Note),
                            })
                            .collect();
                        Some((internal, ins))
                    })
                    .collect();
            }
            "mixer" => p.mixer = mixer(n, unknown),
            "instbox" => p.boxes.push(inst_box(n, unknown)),
            "bleed" => p.bleed = bleed(n, unknown),
            k if PRESET_COSMETIC.contains(&k) => {}
            _ => unknown.add("preset", n),
        }
    }
}

fn bleed(n: &Node, unknown: &mut Unknowns) -> Vec<(String, Vec<(String, f64)>)> {
    n.children()
        .iter()
        .map(|pos| {
            let mut levels = Vec::new();
            for c in pos.children() {
                match c.key() {
                    "leakvolume" | "leakvol" => merge_leaks(&mut levels, &leak_levels(c.args())),
                    _ => unknown.add(&format!("preset.bleed {}", pos.key()), c),
                }
            }
            (pos.key().to_owned(), levels)
        })
        .collect()
}

fn laylims(n: &Node) -> Vec<(String, Vec<i32>)> {
    n.children()
        .iter()
        .map(|l| {
            let v = l
                .args()
                .iter()
                .filter_map(|a| a.text.parse().ok())
                .collect();
            (l.key().to_owned(), v)
        })
        .collect()
}

fn inst_box(n: &Node, unknown: &mut Unknowns) -> InstBox {
    let mut b = InstBox::default();
    for c in n.children() {
        match c.key() {
            "xpad" => {
                for x in c.children() {
                    match x.key() {
                        "pos" => b.position = x.arg(0).unwrap_or_default().to_owned(),
                        "laylims" => b.laylims = laylims(x),
                        "mastermics" | "micmap" => {}
                        _ => unknown.add("preset.instbox.xpad", x),
                    }
                }
            }
            "drum" => {
                b.drum = c
                    .arg(0)
                    .zip(c.arg(1))
                    .map(|(d, t)| (d.to_owned(), t.to_owned()))
            }
            "pads" => {
                for pad in c.children() {
                    let name = pad.arg(0).unwrap_or_default().to_owned();
                    let mut laws = PadLaws::default();
                    laws.apply(
                        pad.children(),
                        &format!("preset.instbox.pad {name}"),
                        unknown,
                    );
                    b.pads.push((name, laws));
                }
            }
            "alias" => {
                if let Some(pad) = c.arg(0) {
                    let notes = c.args().iter().skip(1).filter_map(|a| a.text.parse().ok());
                    b.aliases.push((pad.to_owned(), notes.collect()));
                }
            }
            _ => unknown.add("preset.instbox", c),
        }
    }
    b
}

fn mixer(n: &Node, unknown: &mut Unknowns) -> Mixer {
    let mut m = Mixer::default();
    for c in n.children() {
        let index = c.num(0).map(|v| v as u32);
        match (c.key(), index) {
            ("buss", Some(i)) => m.busses.push((i, channel(c, unknown))),
            ("output", Some(i)) => m.outputs.push((i, channel(c, unknown))),
            _ if c.block.is_some() => m.channels.push(channel(c, unknown)),
            // Plugin latency compensation: no law the instrument carries.
            ("latcomp", _) => {}
            _ => unknown.add("preset.mixer", c),
        }
    }
    m
}

const CHANNEL_KEPT: &[&str] = &["sidechain"];
/// Channel labels and layout: no effect on sound.
const CHANNEL_COSMETIC: &[&str] = &["guiix", "hidden", "presetname", "username"];

fn channel(n: &Node, unknown: &mut Unknowns) -> Channel {
    let mut ch = Channel {
        name: n.key().to_owned(),
        pan: 0.5,
        volume: 1.0,
        phasereverse: false,
        mute: false,
        solo: false,
        nobleed: false,
        leakvol: 1.0,
        xtrafade: 0.0,
        route: None,
        effects: Vec::new(),
        sends: Vec::new(),
        other: Vec::new(),
    };
    for c in n.children() {
        let on = || c.num(0).is_some_and(|v| v != 0.0);
        match c.key() {
            "pan" => ch.pan = c.num(0).unwrap_or(0.5),
            "volume" => ch.volume = c.num(0).unwrap_or(1.0),
            "phasereverse" => ch.phasereverse = on(),
            "mute" => ch.mute = on(),
            "solo" => ch.solo = on(),
            "nobleed" => ch.nobleed = on(),
            "leakvol" => ch.leakvol = c.num(0).unwrap_or(1.0),
            "xtrafade" => ch.xtrafade = c.num(0).unwrap_or(0.0),
            "route" | "track" => ch.route = route(c).or(ch.route),
            "send" if c.block.is_some() => ch.sends.extend(send(c)),
            "effect" if c.block.is_some() => ch.effects.push(effect_slot(c)),
            k if CHANNEL_KEPT.contains(&k) => ch.other.push(c.clone()),
            k if CHANNEL_COSMETIC.contains(&k) => {}
            _ => unknown.add("preset.mixer channel", c),
        }
    }
    ch
}

fn effect_slot(n: &Node) -> EffectSlot {
    let mut e = EffectSlot {
        slot: n.num(0).map_or(0, |v| v as u32),
        id: 0,
        active: true,
        params: Vec::new(),
        other: Vec::new(),
    };
    for c in n.children() {
        match (c.key(), c.key().parse::<u32>()) {
            ("effect", _) => e.id = c.num(0).map_or(0, |v| v as u32),
            ("active", _) => e.active = c.num(0).is_none_or(|v| v != 0.0),
            (_, Ok(i)) => e.params.extend(c.num(0).map(|v| (i, v))),
            _ => e.other.push(c.clone()),
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::text::parse;

    #[test]
    fn instrument_groups_report_unknown_top_level_blocks() {
        let nodes = parse("name Hats {\nnote 44\n}\n\ngroup {\nCL_R 0.05\nO5_R 1.0\n}\n").unwrap();
        let mut unknown = Unknowns::default();
        let groups = instrument_groups(&nodes, &mut unknown);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].notes, [44]);
        assert_eq!(
            unknown.0,
            [("instrumentgroups".to_owned(), "group".to_owned(), 5)]
        );
    }

    #[test]
    fn a_leak_mic_without_a_level_reuses_the_last() {
        let nodes = parse("leakvolume Oh 0.4 AmbNear Room 0.2 Hats\n").unwrap();
        let mut laws = PadLaws::default();
        laws.apply(&nodes, "pad", &mut Unknowns::default());
        let want: Vec<(String, f64)> =
            [("Oh", 0.4), ("AmbNear", 0.4), ("Room", 0.2), ("Hats", 0.2)]
                .iter()
                .map(|(m, l)| ((*m).to_owned(), *l))
                .collect();
        assert_eq!(laws.leakvolume, want);
    }

    #[test]
    fn pad_laws_layer_default_then_pad_then_preset() {
        let pc = parse(
            "defaultpad {\nusemic Oh OhR\nvelvol\ncycle S\nlaylim 6 4 6\nmaxpoly 4\n}\n\
             pad {\nname snareV\npvolume 3.35\nvelvol 0\nfade 1\nfadetime 0.25\nautoattack 1.1\n}\n\
             pad snareV {\nsubstitute snareSL\n}\nalias snareV 67\nalias snareV 68\n\
             group MUTE m {\nfade 0.18\nmember crash1\nmember crash1M\n}\n",
        )
        .unwrap();
        let mut unknown = Unknowns::default();
        let pc = padconf(&pc, &mut unknown);
        assert!(unknown.0.is_empty(), "{unknown:?}");
        let mut laws = pc.laws("snareV");
        assert_eq!(
            laws.usemic.as_deref(),
            Some(&["Oh".to_owned(), "OhR".to_owned()][..])
        );
        assert_eq!(
            (laws.velvol, laws.pvolume, laws.maxpoly),
            (Some(0.0), Some(3.35), Some(4))
        );
        assert_eq!(laws.substitute.as_deref(), Some("snareSL"));
        assert_eq!(
            laws.uncarried.iter().map(Node::key).collect::<Vec<_>>(),
            ["autoattack"]
        );
        assert_eq!(pc.aliases, [("snareV".to_owned(), vec![67, 68])]);
        assert_eq!(pc.groups[0].kind.as_deref(), Some("MUTE"));
        assert_eq!(pc.groups[0].members, ["crash1", "crash1M"]);

        let preset = PadLaws {
            maxpoly: Some(8),
            ..PadLaws::default()
        };
        overlay(&mut laws, &preset);
        assert_eq!((laws.maxpoly, laws.pvolume), (Some(8), Some(3.35)));
    }

    /// A later setting changes only what it names: one knee end, a flag
    /// back to 0, one mic's bleed level.
    #[test]
    fn a_pad_overlays_the_default_field_by_field() {
        let (low, high, pad_low) = (10.0, 100.0, 30.0);
        let (oh, room, pad_oh) = (0.5, 0.2, 0.1);
        let text = format!(
            "defaultpad {{\nvelocityknee L {low} H {high}\nblocknoteoff 1\nnohardsemi\n\
             leakvolume Oh {oh} Room {room}\n}}\n\
             pad {{\nname a\nvelocityknee L {pad_low}\nblocknoteoff 0\nleakvolume Oh {pad_oh}\n}}\n"
        );
        let pc = padconf(&parse(&text).unwrap(), &mut Unknowns::default());
        let laws = pc.laws("a");
        assert_eq!(
            laws.velocityknee,
            Some(Knee {
                low: Some(pad_low),
                high: Some(high)
            })
        );
        assert_eq!(laws.blocknoteoff, Some(false));
        assert_eq!(laws.nohardsemi, Some(true));
        let leak: BTreeMap<&str, f64> = laws
            .leakvolume
            .iter()
            .map(|(m, l)| (m.as_str(), *l))
            .collect();
        assert_eq!(leak, BTreeMap::from([("Oh", pad_oh), ("Room", room)]));
        assert_eq!(pc.laws("b").blocknoteoff, Some(true));
    }

    /// `bleed { "<position>" { leakvolume … } }` is read per position, and
    /// `send n` past a file's 16 slots names the second bank's pair `n - 16`.
    #[test]
    fn bleed_blocks_and_second_bank_sends_are_read() {
        let (oh, tom) = (0.05, 0.09);
        let text = format!(
            "bleed {{\n\"Hats\" {{\nleakvolume \"Oh\" {oh}\n}}\n\"Ride1\" {{\nleakvolume \"Hats\" 0 \"Tom1\" {tom} \"Tom2\"\n}}\n}}\n\
             mixer {{\nKick {{\nsend 6 {{\nactive 1\n}}\nsend 22 {{\nactive 1\n}}\nsend 3 8 {{\nactive 1\n}}\nsend 9 8 {{\nactive 1\n}}\n}}\n}}\n"
        );
        let mut unknown = Unknowns::default();
        let p = preset(&parse(&text).unwrap(), &mut unknown);
        assert!(unknown.0.is_empty(), "{unknown:?}");
        let own = |s: &str, m: &[(&str, f64)]| -> (String, Vec<(String, f64)>) {
            (
                s.to_owned(),
                m.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
            )
        };
        assert_eq!(
            p.bleed,
            [
                own("Hats", &[("Oh", oh)]),
                own("Ride1", &[("Hats", 0.0), ("Tom1", tom), ("Tom2", tom)])
            ]
        );
        let sends: Vec<(u32, bool)> = p.mixer.channels[0]
            .sends
            .iter()
            .map(|s| (s.pair, s.second))
            .collect();
        // 16 slots: 6 first bank, 22 second bank's 22 - 16; 8 slots: 3 first, 9 second's 9 - 8.
        assert_eq!(
            sends,
            [(6, false), (22 - 16, true), (3, false), (9 - 8, true)]
        );
    }

    #[test]
    fn unknown_keys_are_kept_with_context_and_line() {
        let mut unknown = Unknowns::default();
        let pc = padconf(
            &parse("pad {\nname a\nwobble 3\n}\n").unwrap(),
            &mut unknown,
        );
        assert_eq!(pc.pads.len(), 1);
        assert_eq!(
            unknown.0,
            [("padconf.pad a".to_owned(), "wobble".to_owned(), 3)]
        );
    }

    #[test]
    fn uberconf_positions_drums_pads_and_kits() {
        let text = "sticks {\nDrumsticks DS\n}\nkicktools {\nFelt FK\n}\npositions {\n\
            TEMPLATE Std\nclose Oh\npads {\nride$1 RD_R Bow\nride$1T none \"Trig\"\n}\nEND\n\
            Kick 01 {\ncrsensitive\nkicktool\nclose Kick\n1822GMS KD01 \"18x22^ GMS\"\npads {\nkickR FH_R Hit\n}\n}\n\
            Ride1 ANY {\nUSE Std 1\n20Ride RI01_01 \"20^ Ride\" reverse\n}\n}\n\
            drumsets {\n\"Basic\" {\ndrums {\nsticks \"Drumsticks\"\nkicktool \"Felt\"\nKick 1822GMS\n}\n}\n}\n";
        let mut unknown = Unknowns::default();
        let u = uber(&parse(text).unwrap(), &mut unknown);
        assert!(unknown.0.is_empty(), "{unknown:?}");
        assert_eq!(u.sticks, [("Drumsticks".to_owned(), "DS".to_owned())]);
        let kick = &u.positions[0];
        assert!(kick.kicktool);
        assert_eq!(
            (kick.number.as_str(), kick.close.as_slice()),
            ("01", &["Kick".to_owned()][..])
        );
        assert_eq!(kick.drums[0].title, "18x22\" GMS");
        let ride = &u.positions[1];
        assert_eq!(ride.number, "ANY");
        assert_eq!(ride.drums[0].flags, ["reverse"]);
        assert_eq!(ride.pads[0].art.as_deref(), Some("RD_R"));
        assert_eq!(ride.pads[1].art, None);
        assert_eq!(u.kits[0].drums, [("Kick".to_owned(), "1822GMS".to_owned())]);
    }

    #[test]
    fn s20_preset_reads_kit_usage_midi_and_mixer() {
        let text = "#V 2.0\nversion 3\nHQ {\nsoundlib \"SL-AVATAR\"\nmastervol 0.6\n}\n\
            laylims {\n\"Kick\" 6 6 6\n}\ndrums {\nsticks \"Drumsticks\"\n\"Kick\" \"1822GMS\"\n\"Tom3\" \"\"\n}\n\
            pads {\npad kickR {\ncycle S\nmaxpoly 4\n}\n}\nusage {\n\"Kick\" ALL NOT \"SnareTop\"\n\"Snare\" \"SnareTop\" \"Oh\"\n}\n\
            bleed {\n}\npadsound {\npad kickR {\nfadetime 0.2\n}\n}\nmidi {\nn 36 36 34\nn 132 132 CC1\n}\n\
            mixer {\nKick {\npan 0.5\nvolume 0.9\nroute 16\neffect 0 {\neffect 1\nactive 1\n0 0.5\n}\n}\nbuss 0 {\nroute 0\n}\noutput 0 {\n}\n}\n";
        let mut unknown = Unknowns::default();
        let p = preset(&parse(text).unwrap(), &mut unknown);
        assert!(unknown.0.is_empty(), "{unknown:?}");
        assert_eq!(p.soundlib, "SL-AVATAR");
        assert_eq!(p.kit.drums, [("Kick".to_owned(), "1822GMS".to_owned())]);
        let laws = &p.pads[0].1;
        assert_eq!((laws.maxpoly, laws.fadetime), (Some(4), Some(0.2)));
        assert!(p.usage[0].1.uses("Oh") && !p.usage[0].1.uses("SnareTop"));
        assert!(p.usage[1].1.uses("Oh") && !p.usage[1].1.uses("Kick"));
        assert_eq!(
            p.midi[1],
            (132, vec![NoteIn::Note(132), NoteIn::Controller(1)])
        );
        let kick = &p.mixer.channels[0];
        assert_eq!(
            (
                kick.route,
                kick.effects[0].id,
                kick.effects[0].params.clone()
            ),
            (Some(Route::Raw(16)), 1, vec![(0, 0.5)])
        );
        assert_eq!((p.mixer.busses.len(), p.mixer.outputs.len()), (1, 1));
    }
}
