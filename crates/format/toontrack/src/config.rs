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
    /// `velvoldown`: velocities above a layer's nominal play the next louder
    /// layer scaled down rather than the lower layer scaled up.
    pub velvoldown: Option<bool>,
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
    /// Delay in seconds before `fadestart` / fade begins (`fadeonset`).
    pub fadeonset: Option<f64>,
    /// Round robins cycle in turn rather than at random.
    pub alternate: Option<bool>,
    /// Takes kept per layer in the soft, main and hard regions
    /// (`laylim 6 4 6`); negative: no cap.
    pub laylim: Option<Vec<i32>>,
    pub semimax: Option<f64>,
    pub maxpoly: Option<u16>,
    /// Voice-steal fade time in seconds (`polytime`; SD3 default `0.0002` s).
    pub polytime: Option<f64>,
    /// Envelope attack time in seconds (`attack`).
    pub attack: Option<f64>,
    /// Envelope decay time in seconds (`decay`).
    pub decay: Option<f64>,
    /// Envelope sustain level, linear `0..=1` (`sustain`, default `1.0`).
    pub sustain: Option<f64>,
    /// Envelope hold/sustain time in seconds (`sustaintime`).
    pub sustaintime: Option<f64>,
    /// Sample start offset in seconds (`offset`).
    pub offset: Option<f64>,
    pub fade: Option<f64>,
    pub fadetime: Option<f64>,
    pub fadestart: Option<f64>,
    pub faderatio: Option<f64>,
    /// Pad level, linear (`pvolume` and padback `volume`).
    pub pvolume: Option<f64>,
    pub volume: Option<f64>,
    /// Pitch as a playback ratio (`pitch 0.94`).
    pub pitch: Option<f64>,
    /// Load-time pitch ratio (`loadpitch 0.94`); used when `pitch` is absent.
    pub loadpitch: Option<f64>,
    /// Multi-hit emulation (MHE) attack-shaping factor (`autoattack 1.1`).
    pub autoattack: Option<f64>,
    /// Enables (`true`) or disables (`false`) MHE auto-attack (`autoattackctrl 0/1`).
    pub autoattackctrl: Option<bool>,
    /// MHE auto-attack ramp duration in seconds (`autoattacktime 0.07`).
    pub autoattacktime: Option<f64>,
    /// MHE auto-attack initial linear level, `0..=1` (`autoattacklevel 0.65`).
    pub autoattacklevel: Option<f64>,
    /// Reverse playback (`reverse` / `reversesound`) and reverse fade time (`reversetime`).
    pub reverse: Option<bool>,
    pub reversetime: Option<f64>,
    /// Per-mic bleed levels, linear (`leakvolume Oh 0.39 AmbNear 0.58`).
    pub leakvolume: Vec<(String, f64)>,
    /// The velocity knee (`velocityknee L 20`, `velocityknee H 127`).
    pub velocityknee: Option<Knee>,
    /// Moves the knee (`softlev 1.5`); 1 leaves it.
    pub softlev: Option<f64>,
    /// Disables `softlev` knee shifting (`softlevoff`).
    pub softlevoff: Option<bool>,
    /// Velocity/controller transformer bounds & cap (`lo`, `hi`, `lim`, `lolim`, `veladd`, `velgate`, `velorder`, `velmodifier`, `veltrafooff`, `maxslope`, `veldiscr`, `humanizeoff`).
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    pub lim: Option<f64>,
    pub lolim: Option<f64>,
    pub veladd: Option<f64>,
    pub velgate: Option<bool>,
    pub velorder: Option<bool>,
    pub velmodifier: Option<f64>,
    pub veltrafooff: Option<bool>,
    pub maxslope: Option<f64>,
    pub veldiscr: Option<i32>,
    pub humanizeoff: Option<bool>,
    /// Velocity/controller curve breakpoints (`curve { i x y }`), 0..=1 each.
    pub curve: Option<Vec<(f64, f64)>>,
    /// Flags are `None` until a setting names them, so a later `0` clears
    /// an earlier `1`.
    pub blocknoteoff: Option<bool>,
    pub sendnoteoff: Option<bool>,
    /// A control pad: it makes no sound of its own (`nosound` / `dummy`).
    pub nosound: Option<bool>,
    pub dummy: Option<bool>,
    /// The pad played when this one has no takes in the chosen drum.
    pub substitute: Option<String>,
    /// The pad whose takes this one plays (`soundsource`).
    pub soundsource: Option<String>,
    /// Target pad for `aftertouchrelay` / `noteoffrelay` (`aftertoucher <pad>`).
    pub aftertoucher: Option<String>,
    /// Polyphonic aftertouch relays a note to `aftertoucher` (`aftertouchrelay`).
    pub aftertouchrelay: Option<bool>,
    /// Note-off relays a note to `aftertoucher` (`noteoffrelay`).
    pub noteoffrelay: Option<bool>,
    /// Laws we read but do not carry yet, by key, for diagnostics.
    pub uncarried: Vec<Node>,
}

/// Pad keys we know but do not carry (census of every padconf and preset).
const PAD_UNCARRIED: &[&str] = &[
    "blocksounds",
    "futurehit",
    "futureimmediate",
    "futureveltempo",
    "gather",
    "gatheroffset",
    "key",
    "pitchtype",
    "velrange",
    "xtrafade",
];

impl PadLaws {
    /// Effective playback pitch ratio: explicit `pitch` takes precedence over
    /// load-time `loadpitch` (presets that write both set them equal).
    #[must_use]
    pub fn effective_pitch(&self) -> Option<f64> {
        self.pitch.or(self.loadpitch).filter(|p| *p > 0.0)
    }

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
            "velvoldown" => self.velvoldown = Some(flag_or_num(n) != 0.0),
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
            "fadeonset" => self.fadeonset = n.num(0),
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
            "polytime" => self.polytime = n.num(0),
            "attack" => self.attack = n.num(0),
            "decay" => self.decay = n.num(0),
            "sustain" => self.sustain = n.num(0),
            "sustaintime" => self.sustaintime = n.num(0),
            "offset" => self.offset = n.num(0),
            "fade" => self.fade = Some(flag_or_num(n)),
            "fadetime" => self.fadetime = n.num(0),
            "fadestart" => self.fadestart = n.num(0),
            "faderatio" => self.faderatio = Some(flag_or_num(n)),
            "pvolume" => self.pvolume = n.num(0),
            "volume" => self.volume = n.num(0),
            "pitch" => self.pitch = n.num(0),
            "loadpitch" => self.loadpitch = n.num(0),
            "autoattack" => self.autoattack = n.num(0),
            "autoattackctrl" => self.autoattackctrl = Some(flag_or_num(n) != 0.0),
            "autoattacktime" => self.autoattacktime = n.num(0),
            "autoattacklevel" => self.autoattacklevel = n.num(0),
            "reverse" | "reversesound" => self.reverse = Some(flag_or_num(n) != 0.0),
            "reversetime" => self.reversetime = n.num(0),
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
            "softlevoff" => self.softlevoff = Some(flag_or_num(n) != 0.0),
            "lo" => self.lo = n.num(0),
            "hi" => self.hi = n.num(0),
            "lim" => self.lim = n.num(0),
            "lolim" => self.lolim = n.num(0),
            "veladd" => self.veladd = n.num(0),
            "velgate" => self.velgate = Some(flag_or_num(n) != 0.0),
            "velorder" => self.velorder = Some(flag_or_num(n) != 0.0),
            "velmodifier" => self.velmodifier = n.num(0),
            "veltrafooff" => self.veltrafooff = Some(flag_or_num(n) != 0.0),
            "maxslope" => self.maxslope = n.num(0),
            "veldiscr" => self.veldiscr = n.num(0).map(|v| v as i32),
            "humanizeoff" => self.humanizeoff = Some(flag_or_num(n) != 0.0),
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
            "dummy" => self.dummy = Some(flag_or_num(n) != 0.0),
            "substitute" => self.substitute = n.arg(0).map(str::to_owned),
            "soundsource" => self.soundsource = n.arg(0).map(str::to_owned),
            "aftertoucher" => self.aftertoucher = n.arg(0).map(str::to_owned),
            "aftertouchrelay" => self.aftertouchrelay = Some(flag_or_num(n) != 0.0),
            "noteoffrelay" => self.noteoffrelay = Some(flag_or_num(n) != 0.0),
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
    /// Stereo sample input pairing (`stereo in ...`).
    pub stereo_in: bool,
    /// Stereo mixer output pairing (`stereo ... out`).
    pub stereo_out: bool,
    /// Room ambience decay/pre-delay time in seconds (`roomtime 0.08`).
    pub roomtime: Option<f64>,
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
                stereo_in: false,
                stereo_out: false,
                roomtime: None,
            };
            for c in m.children() {
                match c.key() {
                    "name" => {}
                    "mixname" => mic.mixname = c.arg(0).map(str::to_owned),
                    "pan" => mic.pan = c.num(0).unwrap_or(0.5),
                    "volume" => mic.volume = c.num(0).unwrap_or(1.0),
                    "nobleed" => mic.nobleed = flag_or_num(c) != 0.0,
                    "ambientoffset" => mic.ambient = true,
                    "stereo" => {
                        if c.args().is_empty() {
                            mic.stereo_in = true;
                            mic.stereo_out = true;
                        } else if let Some(v) = c.num(0) {
                            let on = v != 0.0;
                            mic.stereo_in = on;
                            mic.stereo_out = on;
                        } else {
                            for a in c.args() {
                                if a.text.eq_ignore_ascii_case("in") {
                                    mic.stereo_in = true;
                                } else if a.text.eq_ignore_ascii_case("out") {
                                    mic.stereo_out = true;
                                }
                            }
                        }
                    }
                    "roomtime" => mic.roomtime = c.num(0),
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

/// How a `TRANSMUTE` group measures attenuation across ring time `[ref]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransmuteTimeMode {
    Time,
    TimeIx,
    Level,
}

/// Typed `TRANSMUTE` metadata parsed from a `PadGroup` (`crossfade`, `loss`, etc.).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransmuteMeta {
    pub velloss: Option<f64>,
    pub loss: Option<f64>,
    pub time_mode: Option<TransmuteTimeMode>,
    pub match_at_start: bool,
    pub match_phase: bool,
    pub volvel: bool,
    pub skip_frontal: bool,
}

/// Typed `DISTRIBUTION` metadata parsed from a `PadGroup`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DistributionMeta {
    pub transmute: bool,
    pub start_action: bool,
    pub transition: bool,
    pub split: bool,
    pub ignore0: bool,
    pub velocity: Option<i32>,
    pub timelimit: Option<f64>,
    pub start2: bool,
    pub block_ctrl_tm: bool,
    pub skip_up: bool,
    pub skip_down: bool,
}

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
    /// Parsed `TRANSMUTE` transition metadata.
    pub transmute_meta: TransmuteMeta,
    /// Parsed `DISTRIBUTION` metadata.
    pub distribution_meta: DistributionMeta,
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
        dummy,
        usemic,
        velvol,
        velvoldown,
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
        fadeonset,
        alternate,
        laylim,
        semimax,
        maxpoly,
        polytime,
        attack,
        decay,
        sustain,
        sustaintime,
        offset,
        fade,
        fadetime,
        fadestart,
        faderatio,
        pvolume,
        volume,
        pitch,
        loadpitch,
        autoattack,
        autoattackctrl,
        autoattacktime,
        autoattacklevel,
        reverse,
        reversetime,
        softlev,
        softlevoff,
        lo,
        hi,
        lim,
        lolim,
        veladd,
        velgate,
        velorder,
        velmodifier,
        veltrafooff,
        maxslope,
        veldiscr,
        humanizeoff,
        curve,
        substitute,
        soundsource,
        aftertoucher,
        aftertouchrelay,
        noteoffrelay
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
        transmute_meta: TransmuteMeta::default(),
        distribution_meta: DistributionMeta::default(),
        other: Vec::new(),
    };
    for c in n.children() {
        match c.key() {
            "member" => g.members.extend(c.arg(0).map(str::to_owned)),
            "map" => g.maps.extend(c.num(0)),
            "fade" => g.fade = c.num(0),
            "crossfade" => g.crossfade = c.num(0),
            "velloss" => g.transmute_meta.velloss = c.num(0),
            "loss" => g.transmute_meta.loss = c.num(0),
            "time" => g.transmute_meta.time_mode = Some(TransmuteTimeMode::Time),
            "timeix" => g.transmute_meta.time_mode = Some(TransmuteTimeMode::TimeIx),
            "level" => g.transmute_meta.time_mode = Some(TransmuteTimeMode::Level),
            "matchatstart" => g.transmute_meta.match_at_start = true,
            "matchphase" => g.transmute_meta.match_phase = true,
            "volvel" => g.transmute_meta.volvel = true,
            "skipfrontal" => g.transmute_meta.skip_frontal = true,
            "transmute" => g.distribution_meta.transmute = true,
            "startaction" => g.distribution_meta.start_action = true,
            "transition" => g.distribution_meta.transition = true,
            "split" => g.distribution_meta.split = true,
            "ignore0" => g.distribution_meta.ignore0 = true,
            "velocity" => g.distribution_meta.velocity = c.num(0).map(|v| v as i32),
            "timelimit" => g.distribution_meta.timelimit = c.num(0),
            "start2" => g.distribution_meta.start2 = true,
            "blockctrltm" => g.distribution_meta.block_ctrl_tm = true,
            "skip" => {
                for a in c.args() {
                    if a.text.eq_ignore_ascii_case("up") {
                        g.distribution_meta.skip_up = true;
                    } else if a.text.eq_ignore_ascii_case("down") {
                        g.distribution_meta.skip_down = true;
                    }
                }
            }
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
            // Product and Id identify the library in the mapping editor.
            if matches!(n.key(), "Product" | "Id") && n.block.is_none() && n.args().len() == 1 {
                continue;
            }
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
            // Named articulation grades are editor metadata, distinct
            // from the controller thresholds in the pad configuration.
            "group"
                if c.arg(0).is_some()
                    && !c.children().is_empty()
                    && c.children().iter().all(|grade| {
                        grade.block.is_none()
                            && grade.args().len() == 1
                            && grade.num(0).is_some_and(|v| (0.0..=1.0).contains(&v))
                    }) => {}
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
    /// Optional external sidechain channel name (`sidechain "<ch>"`).
    pub sidechain: Option<String>,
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

/// Where in the channel strip a send taps signal (`[ref]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SendTap {
    /// `pre`: before the channel's insert effects and fader (SD3 mode 1).
    PreFx,
    /// `post`: after the channel's insert effects, before its fader/pan (SD3 mode 0, default).
    #[default]
    PostFxPreFader,
    /// `post fader`: after the channel's insert effects and fader (SD3 mode 2).
    PostFader,
}

/// A channel's send (`send n [count] { active pan volume pre|post|post fader }`).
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
    /// Where the send taps signal (`pre` / `post` / `post fader`).
    pub tap: SendTap,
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
        tap: SendTap::PostFxPreFader,
    };
    for c in n.children() {
        let on = || c.num(0).is_none_or(|v| v != 0.0);
        match c.key() {
            "active" => out.active = on(),
            "blocked" => out.blocked = on(),
            "pan" => out.pan = c.num(0).unwrap_or(0.5),
            "volume" => out.volume = c.num(0).unwrap_or(1.0),
            "pre" => {
                out.tap = if on() {
                    SendTap::PreFx
                } else {
                    SendTap::PostFxPreFader
                };
            }
            "post" => {
                out.tap = if c.arg(0) == Some("fader") {
                    SendTap::PostFader
                } else {
                    SendTap::PostFxPreFader
                };
            }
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
    /// Solo-safe flag (`soloout`: stays audible when other channels are soloed).
    pub soloout: bool,
    pub nobleed: bool,
    /// Bleed level, linear.
    pub leakvol: f64,
    /// Per-channel fade modifier: negative adds `-xtrafade` seconds to fades;
    /// positive fades every hit from start to silence over `xtrafade` of its
    /// pitched sample length.
    pub xtrafade: f64,
    /// Explicit destination (`route buss N`, `route output N`, `route N`).
    pub route: Option<Route>,
    /// Mixer track index (`track N`); used as raw route only when `route` is absent.
    pub track: Option<i32>,
    /// Optional channel-level sidechain source (`sidechain "<ch>"`).
    pub sidechain: Option<String>,
    pub effects: Vec<EffectSlot>,
    /// `send n { … }`: taps onto bus pair `n`.
    pub sends: Vec<Send>,
    /// Other uncarried entries, kept for diagnostics.
    pub other: Vec<Node>,
}

impl Channel {
    /// Effective destination route: explicit `route` takes precedence over `track`.
    #[must_use]
    pub fn effective_route(&self) -> Option<Route> {
        self.route.or_else(|| self.track.map(Route::Raw))
    }
}

/// `mixer`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mixer {
    /// Mic channels by name.
    pub channels: Vec<Channel>,
    pub busses: Vec<(u32, Channel)>,
    pub outputs: Vec<(u32, Channel)>,
}

/// One entry of an SD3 `mastermics` table (`"Kick" "Kick In" 0 0`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MicMapEntry {
    pub mic: String,
    pub label: String,
    pub stereo: bool,
    pub index: i32,
}

/// Maps one X-drum mic channel into the host kit's mixer, either by master mic
/// name (SD2 `micass`) or by master mic index (SD3 `micmap`, `-1` = unmapped).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MicMapping {
    pub source: String,
    pub target_name: Option<String>,
    pub target_index: Option<i32>,
    pub stereo: bool,
}

/// One `stack` / `stacku` / `istack` link inside an SD3 `instbox`
/// (`stack <id> <host_xpad> <host_pad> <target_xpad> <target_pad>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StackLink {
    pub id: u32,
    pub host_xpad: u32,
    pub host_pad: String,
    pub target_xpad: u32,
    pub target_pad: String,
}

/// One target pad inside an SD2 `midinode` block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MidiNodeTarget {
    /// `None` for the main kit (`n <internal>`), `Some(idx)` for an X-pad (`x <idx> n <internal>`).
    pub xpad: Option<u32>,
    pub internal: u16,
    pub vel_lo: u8,
    pub vel_hi: u8,
}

/// One named MIDI routing node from a `midinode` block (`CombinedPresets`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MidiNode {
    pub name: String,
    pub targets: Vec<MidiNodeTarget>,
    /// MIDI note numbers bound to this node via `m "<name>" <note>`.
    pub triggers: Vec<u8>,
}

/// One drum box of an SD3 preset (`instbox N { xpad 0 LIB { pos … } drum … pads … }`)
/// or an SD2 `xpads { xpad N LIB { … } }` entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstBox {
    /// Library id named by `xpad <idx> <LIB_ID>`, if any.
    pub soundlib: Option<String>,
    /// X-pad index (`xpad <idx> …`).
    pub xpad_index: Option<u32>,
    pub position: String,
    /// The drum id (`SD64`) or code (`18Sabian2`) and the tool name (`Drumsticks`).
    pub drum: Option<(String, String)>,
    pub laylims: Vec<(String, Vec<i32>)>,
    pub pads: Vec<(String, PadLaws)>,
    pub aliases: Vec<(String, Vec<u16>)>,
    pub mastermics: Vec<MicMapEntry>,
    pub micmap: Vec<MicMapping>,
    pub stacks: Vec<StackLink>,
}

/// A `.s20` project, `.sd3p`/`.s3p`/`.ezd` preset, or entry from
/// `compoundpresetconf` / `CombinedPresets`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preset {
    /// The library it plays (`SL-AVATAR`).
    pub soundlib: String,
    pub mastervol: Option<f64>,
    /// `.s20`: per position.
    pub laylims: Vec<(String, Vec<i32>)>,
    /// `.s20`: the kit.
    pub kit: KitDef,
    /// `.s20`: per pad laws, then `padsound`/`padcontrol`/`padvol`/`padpitch`/`padpoly`/`padsoftvel`.
    pub pads: Vec<(String, PadLaws)>,
    pub usage: Vec<(String, Usage)>,
    /// `.s20`: per position, its pads' bleed levels per mic
    /// (`bleed { "Hats" { leakvolume "Oh" 0.05 } }`), under each pad's own.
    pub bleed: Vec<(String, Vec<(String, f64)>)>,
    /// (internal note, what plays it).
    pub midi: Vec<(u16, Vec<NoteIn>)>,
    /// SD2 `midinode` routing tables (`CombinedPresets`).
    pub midinodes: Vec<MidiNode>,
    pub mixer: Mixer,
    /// `.sd3p` `instbox` entries and SD2 `xpads` X-drums.
    pub boxes: Vec<InstBox>,
    /// Hi-hat splash trigger (`HatsSplash <on> <sensitivity>`).
    pub hats_splash: Option<(bool, f64)>,
    /// Hi-hat pedal mode (`HatsPedalMode hhLibDefault|hhEDrum|hhLegacy|hhNeverTM`).
    pub hats_pedal_mode: Option<String>,
}

/// One named preset inside a `compoundpresetconf` or `CombinedPresets` file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NamedPreset {
    pub submenu: Option<String>,
    pub name: String,
    pub preset: Preset,
}

/// One named mixer preset inside a `mixpresetconf` file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixPreset {
    pub submenu: Option<String>,
    pub name: String,
    pub mixer: Mixer,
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
    "minreq",
    "mixerState",
    "sqlMidiProvider",
    "sqlSoundProvider",
    "submenu",
    "version",
];

/// Reads a `.s20`, `.sd3p`, `.s3p`, `.s3m`, or `.ezd` preset (whose sound may
/// live inside a `SAMPLER` block).
#[must_use]
pub fn preset(nodes: &[Node], unknown: &mut Unknowns) -> Preset {
    let mut p = Preset::default();
    preset_into(nodes, &mut p, unknown);
    p
}

/// Reads all named presets in a `compoundpresetconf` or `CombinedPresets` file.
#[must_use]
pub fn compound_presets(nodes: &[Node], unknown: &mut Unknowns) -> Vec<NamedPreset> {
    let mut out = Vec::new();
    let mut submenu: Option<String> = None;
    for n in nodes {
        if n.key().eq_ignore_ascii_case("submenu") {
            submenu = n.arg(0).map(str::to_owned);
            continue;
        }
        if n.block.is_some() {
            let mut p = Preset::default();
            preset_into(n.children(), &mut p, unknown);
            out.push(NamedPreset {
                submenu: submenu.clone(),
                name: n.key().to_owned(),
                preset: p,
            });
        }
    }
    out
}

/// Reads all named mixer presets in a `mixpresetconf` file.
#[must_use]
pub fn mix_presets(nodes: &[Node], unknown: &mut Unknowns) -> Vec<MixPreset> {
    let mut out = Vec::new();
    let mut submenu: Option<String> = None;
    for n in nodes {
        if n.key().eq_ignore_ascii_case("submenu") {
            submenu = n.arg(0).map(str::to_owned);
            continue;
        }
        if n.block.is_some() {
            out.push(MixPreset {
                submenu: submenu.clone(),
                name: n.key().to_owned(),
                mixer: mixer(n, unknown),
            });
        }
    }
    out
}

/// Overlays a mixer preset onto `preset.mixer`, replacing channels/busses/outputs
/// that share a name or index and appending any new ones.
pub fn apply_mix_preset(preset: &mut Preset, mix: &Mixer) {
    for ch in &mix.channels {
        if let Some(dst) = preset
            .mixer
            .channels
            .iter_mut()
            .find(|c| c.name.eq_ignore_ascii_case(&ch.name))
        {
            *dst = ch.clone();
        } else {
            preset.mixer.channels.push(ch.clone());
        }
    }
    for (idx, ch) in &mix.busses {
        if let Some((_, dst)) = preset.mixer.busses.iter_mut().find(|(i, _)| i == idx) {
            *dst = ch.clone();
        } else {
            preset.mixer.busses.push((*idx, ch.clone()));
        }
    }
    for (idx, ch) in &mix.outputs {
        if let Some((_, dst)) = preset.mixer.outputs.iter_mut().find(|(i, _)| i == idx) {
            *dst = ch.clone();
        } else {
            preset.mixer.outputs.push((*idx, ch.clone()));
        }
    }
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
            "pads" | "padsound" | "padcontrol" | "padvol" | "padpitch" | "padpoly"
            | "padsoftvel" => {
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
            "midinode" => p.midinodes.extend(midinode(n, unknown)),
            "mixer" => p.mixer = mixer(n, unknown),
            "instbox" => p.boxes.push(inst_box(n, unknown)),
            "xpads" => p.boxes.extend(xpads(n, unknown)),
            "bleed" => p.bleed = bleed(n, unknown),
            "HatsSplash" | "hatssplash" => {
                let on = n.num(0).is_none_or(|v| v != 0.0);
                let sens = n.num(1).unwrap_or(0.5);
                p.hats_splash = Some((on, sens));
            }
            "HatsPedalMode" | "hatspedalmode" => {
                p.hats_pedal_mode = n.arg(0).map(str::to_owned);
            }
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

fn mastermics(n: &Node) -> Vec<MicMapEntry> {
    let mut out = Vec::new();
    for c in n.children() {
        if matches!(c.key(), "nrmaster" | "close") {
            continue;
        }
        let Some(label) = c.arg(0) else {
            continue;
        };
        let stereo = c.num(1).is_some_and(|v| v != 0.0);
        let index = c.num(2).map_or(-1, |v| v as i32);
        out.push(MicMapEntry {
            mic: c.key().to_owned(),
            label: label.to_owned(),
            stereo,
            index,
        });
    }
    out
}

fn micmap(n: &Node) -> Vec<MicMapping> {
    let mut out = Vec::new();
    for c in n.children() {
        if matches!(c.key(), "nrmaster" | "close") {
            continue;
        }
        // SD3 `micmap`: `"PercM-2" "Shaker" 0 10` (label, stereo, master_index)
        // SD2 `micass`: `"Kick" "Kick"` (target_mic_name)
        if let Some(idx) = c.num(2) {
            out.push(MicMapping {
                source: c.key().to_owned(),
                target_name: None,
                target_index: Some(idx as i32),
                stereo: c.num(1).is_some_and(|v| v != 0.0),
            });
        } else if let Some(target) = c.arg(0) {
            out.push(MicMapping {
                source: c.key().to_owned(),
                target_name: Some(target.to_owned()),
                target_index: None,
                stereo: false,
            });
        }
    }
    out
}

fn parse_xpad(c: &Node, b: &mut InstBox, unknown: &mut Unknowns) {
    if let Some(idx) = c.num(0) {
        b.xpad_index = Some(idx as u32);
    }
    if let Some(lib) = c.arg(1) {
        b.soundlib = Some(lib.to_owned());
    }
    for x in c.children() {
        match x.key() {
            "pos" => b.position = x.arg(0).unwrap_or_default().to_owned(),
            "laylims" => b.laylims = laylims(x),
            "mastermics" => b.mastermics = mastermics(x),
            "micmap" => b.micmap = micmap(x),
            "drum" => {
                b.drum = x
                    .arg(0)
                    .map(|d| (d.to_owned(), x.arg(1).unwrap_or_default().to_owned()));
            }
            "drums" => {
                let mut kit = KitDef::default();
                kit_drums(x.children(), &mut kit, "preset.xpad.drums", unknown);
                if let Some((pos, code)) = kit.drums.into_iter().next() {
                    if b.position.is_empty() {
                        b.position = pos;
                    }
                    let tool = kit.sticks.or(kit.kicktool).unwrap_or_default();
                    b.drum = Some((code, tool));
                }
            }
            "pads" => parse_box_pads(x, b, unknown),
            "alias" => parse_box_alias(x, b),
            "coor" | "xmics" | "xmode" => {}
            _ => unknown.add("preset.instbox.xpad", x),
        }
    }
}

fn parse_box_pads(n: &Node, b: &mut InstBox, unknown: &mut Unknowns) {
    for item in n.children() {
        match item.key() {
            "alias" => parse_box_alias(item, b),
            "pad" => {
                let name = item.arg(0).unwrap_or_default().to_owned();
                let mut laws = PadLaws::default();
                laws.apply(
                    item.children(),
                    &format!("preset.instbox.pad {name}"),
                    unknown,
                );
                match b.pads.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, base)) => overlay(base, &laws),
                    None => b.pads.push((name, laws)),
                }
            }
            _ => unknown.add("preset.instbox.pads", item),
        }
    }
}

fn parse_box_alias(c: &Node, b: &mut InstBox) {
    if let Some(pad) = c.arg(0) {
        let notes = c.args().iter().skip(1).filter_map(|a| a.text.parse().ok());
        b.aliases.push((pad.to_owned(), notes.collect()));
    }
}

fn parse_stack_link(c: &Node) -> Option<StackLink> {
    let id = c.num(0)? as u32;
    let host_xpad = c.num(1)? as u32;
    let host_pad = c.arg(2)?.to_owned();
    let target_xpad = c.num(3)? as u32;
    let target_pad = c.arg(4)?.to_owned();
    Some(StackLink {
        id,
        host_xpad,
        host_pad,
        target_xpad,
        target_pad,
    })
}

fn inst_box(n: &Node, unknown: &mut Unknowns) -> InstBox {
    let mut b = InstBox::default();
    for c in n.children() {
        match c.key() {
            "xpad" => parse_xpad(c, &mut b, unknown),
            "drum" => {
                b.drum = c
                    .arg(0)
                    .map(|d| (d.to_owned(), c.arg(1).unwrap_or_default().to_owned()));
            }
            "pads" => parse_box_pads(c, &mut b, unknown),
            "alias" => parse_box_alias(c, &mut b),
            "stack" | "stacku" | "istack" => {
                if let Some(link) = parse_stack_link(c) {
                    b.stacks.push(link);
                }
            }
            "xboxdesc" | "stackdesc" | "stacksedited" => {}
            _ => unknown.add("preset.instbox", c),
        }
    }
    b
}

fn xpads(n: &Node, unknown: &mut Unknowns) -> Vec<InstBox> {
    let mut micass: Vec<(String, Vec<MicMapping>)> = Vec::new();
    let mut boxes = Vec::new();
    for c in n.children() {
        match c.key() {
            "micass" => {
                if let Some(lib) = c.arg(0) {
                    micass.push((lib.to_owned(), micmap(c)));
                }
            }
            "xpad" => {
                let mut b = InstBox::default();
                parse_xpad(c, &mut b, unknown);
                if b.micmap.is_empty()
                    && let Some(lib) = &b.soundlib
                    && let Some((_, map)) = micass.iter().find(|(l, _)| l.eq_ignore_ascii_case(lib))
                {
                    b.micmap.clone_from(map);
                }
                boxes.push(b);
            }
            "xmics" | "xmode" => {}
            _ => unknown.add("preset.xpads", c),
        }
    }
    boxes
}

fn midinode(n: &Node, unknown: &mut Unknowns) -> Vec<MidiNode> {
    let mut nodes: Vec<MidiNode> = Vec::new();
    for c in n.children() {
        match c.key() {
            "node" => {
                let Some(name) = c.arg(0) else {
                    continue;
                };
                let mut targets = Vec::new();
                for t in c.children() {
                    let (xpad, internal) = match t.key() {
                        "n" => (None, t.num(0).map(|v| v as u16)),
                        "x" if t.arg(1) == Some("n") => {
                            (t.num(0).map(|v| v as u32), t.num(2).map(|v| v as u16))
                        }
                        _ => {
                            unknown.add("preset.midinode.node", t);
                            continue;
                        }
                    };
                    let Some(internal) = internal else {
                        continue;
                    };
                    let (vel_lo, vel_hi) = t
                        .child("vels")
                        .and_then(|v| Some((v.num(0)? as u8, v.num(1)? as u8)))
                        .unwrap_or((0, 127));
                    targets.push(MidiNodeTarget {
                        xpad,
                        internal,
                        vel_lo,
                        vel_hi,
                    });
                }
                nodes.push(MidiNode {
                    name: name.to_owned(),
                    targets,
                    triggers: Vec::new(),
                });
            }
            "m" => {
                let Some(name) = c.arg(0) else {
                    continue;
                };
                let Some(note) = c.num(1).and_then(|v| u8::try_from(v as u32).ok()) else {
                    continue;
                };
                if note < 128
                    && let Some(node) = nodes.iter_mut().find(|mn| mn.name == name)
                    && !node.triggers.contains(&note)
                {
                    node.triggers.push(note);
                }
            }
            _ => unknown.add("preset.midinode", c),
        }
    }
    nodes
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
        soloout: false,
        nobleed: false,
        leakvol: 1.0,
        xtrafade: 0.0,
        route: None,
        track: None,
        sidechain: None,
        effects: Vec::new(),
        sends: Vec::new(),
        other: Vec::new(),
    };
    let mut slot_sidechains: Vec<(u32, String)> = Vec::new();
    for c in n.children() {
        let on = || c.num(0).is_some_and(|v| v != 0.0);
        match c.key() {
            "pan" => ch.pan = c.num(0).unwrap_or(0.5),
            "volume" => ch.volume = c.num(0).unwrap_or(1.0),
            "phasereverse" => ch.phasereverse = on(),
            "mute" => ch.mute = on(),
            "solo" => ch.solo = on(),
            "soloout" => ch.soloout = c.num(0).is_none_or(|v| v != 0.0),
            "nobleed" => ch.nobleed = on(),
            "leakvol" => ch.leakvol = c.num(0).unwrap_or(1.0),
            "xtrafade" => ch.xtrafade = c.num(0).unwrap_or(0.0),
            "route" => ch.route = route(c).or(ch.route),
            "track" => ch.track = c.num(0).map(|v| v as i32).or(ch.track),
            "sidechain" => {
                // SD2 `.s20` & `compoundpresetconf`: `sidechain <slot> "<bus>"`
                // binds external sidechain `<bus>` to insert `<slot>`.
                // Single-arg `sidechain "<ch>"` stays channel-level.
                if let (Some(slot_idx), Some(src)) =
                    (c.arg(0).and_then(|s| s.parse::<u32>().ok()), c.arg(1))
                    && !src.is_empty()
                {
                    slot_sidechains.push((slot_idx, src.to_owned()));
                } else {
                    ch.sidechain = c.arg(0).map(str::to_owned);
                }
            }
            "send" if c.block.is_some() => ch.sends.extend(send(c)),
            "effect" if c.block.is_some() => ch.effects.push(effect_slot(c)),
            k if CHANNEL_COSMETIC.contains(&k) => {}
            _ => unknown.add("preset.mixer channel", c),
        }
    }
    for (slot_idx, src) in slot_sidechains {
        if let Some(effect) = ch.effects.iter_mut().find(|e| e.slot == slot_idx) {
            if effect.sidechain.is_none() {
                effect.sidechain = Some(src);
            }
        } else {
            ch.sidechain = Some(src);
        }
    }
    ch
}

fn effect_slot(n: &Node) -> EffectSlot {
    let mut e = EffectSlot {
        slot: n.num(0).map_or(0, |v| v as u32),
        id: 0,
        active: true,
        sidechain: None,
        params: Vec::new(),
        other: Vec::new(),
    };
    for c in n.children() {
        match (c.key(), c.key().parse::<u32>()) {
            ("effect", _) => e.id = c.num(0).map_or(0, |v| v as u32),
            ("active", _) => e.active = c.num(0).is_none_or(|v| v != 0.0),
            ("sidechain", _) => e.sidechain = c.arg(0).map(str::to_owned),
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
             pad {\nname snareV\npvolume 3.35\nvelvol 0\nfade 1\nfadetime 0.25\nautoattack 1.1\nfuturehit 1\n}\n\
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
            (laws.velvol, laws.pvolume, laws.maxpoly, laws.autoattack),
            (Some(0.0), Some(3.35), Some(4), Some(1.1))
        );
        assert_eq!(laws.substitute.as_deref(), Some("snareSL"));
        assert_eq!(
            laws.uncarried.iter().map(Node::key).collect::<Vec<_>>(),
            ["futurehit"]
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
