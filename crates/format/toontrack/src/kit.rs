//! The kit as a document (axiom A4): which drum sits in each position, the
//! pads it plays, each pad's laws and notes. Built from a library and a
//! `.s20`/`.sd3p` preset; the translator is a pure function of it.
//!
//! A take is named `<drum id>_<nn>_<tool>_<articulation>` (`KD01_01_FK_FH_R`):
//! `nn` is the position's number (an `ANY` position's drum ids carry their
//! own), the tool is the kit's sticks (`Drumsticks` → `DS`), or its kick tool
//! for a kick position, or the position's or pad's own `tool`. Measured: the
//! rule names a `soundstats` hit for every sounding pad of all 18 SL-Avatar
//! kits but `snareV` (a brush swirl), which the padconf's `substitute` covers.

use std::collections::BTreeMap;

use crate::config::{
    self, InstBox, InstGroup, Mic, Mixer, NoteIn, PadConf, PadGroup, PadLaws, Position, Preset,
    Unknowns, Usage,
};
use crate::library::Library;

/// Prefix for load-time drum swap options (`"drum.<Position>" -> "<drum code>"`).
pub const DRUM_OPTION_PREFIX: &str = "drum.";

/// One pad of the kit.
#[derive(Clone, Debug, PartialEq)]
pub struct KitPad {
    pub name: String,
    /// Index into [`Kit::positions`].
    pub position: usize,
    /// The hit its takes are named by; `None` for a control pad.
    pub hit: Option<String>,
    pub laws: PadLaws,
    /// MIDI notes that play it.
    pub notes: Vec<u8>,
    /// Internal notes it answers (`alias`), before the preset's MIDI map.
    pub internal: Vec<u16>,
}

/// One filled position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KitPosition {
    pub name: String,
    /// Drum code in `uberconf` and `KitLayout` (`"1822GMS"`).
    pub code: String,
    /// Drum take id (`"KD01"`).
    pub drum: String,
    /// Source library ID when this position came from a cross-library X-drum.
    pub soundlib: Option<String>,
    /// X-pad index when this position came from an `instbox`/`xpad`.
    pub xpad_index: Option<u32>,
    pub close: Vec<String>,
    /// Takes kept per layer, soft/main/hard (the preset's `laylims`).
    pub laylim: Option<Vec<i32>>,
    /// Mics it sounds in, when the preset says.
    pub usage: Option<Usage>,
}

/// Applies load-time drum overrides (`"drum.<Position>" -> "<drum code>"` or
/// `""` / `"None"` to empty the position) onto `preset`. An `.sd3p` keeps
/// its drums in boxes, a `.s20` in its kit: each is edited where it lives,
/// so [`build`] sees each drum once. A new box takes no tool; [`build`]
/// gives it the tool the preset plays that kind of position with.
pub fn apply_overrides(preset: &mut Preset, overrides: &BTreeMap<String, String>) {
    for (key, value) in overrides {
        let Some(pos) = key.strip_prefix(DRUM_OPTION_PREFIX) else {
            continue;
        };
        let empty = value.is_empty() || value.eq_ignore_ascii_case("None");
        if !preset.boxes.is_empty() {
            let at = preset
                .boxes
                .iter()
                .position(|b| b.position.eq_ignore_ascii_case(pos));
            match (at, empty) {
                (Some(i), true) => {
                    if let Some(b) = preset.boxes.get_mut(i) {
                        b.drum = None;
                    }
                }
                (Some(i), false) => {
                    if let Some(b) = preset.boxes.get_mut(i) {
                        let tool = b.drum.take().map(|(_, t)| t).unwrap_or_default();
                        b.drum = Some((value.clone(), tool));
                    }
                }
                (None, false) => preset.boxes.push(InstBox {
                    position: pos.to_owned(),
                    drum: Some((value.clone(), String::new())),
                    ..InstBox::default()
                }),
                (None, true) => {}
            }
            continue;
        }
        if let Some(slot) = preset
            .kit
            .drums
            .iter_mut()
            .find(|(p, _)| p.eq_ignore_ascii_case(pos))
        {
            if empty {
                slot.1.clear();
            } else {
                slot.1.clone_from(value);
            }
        } else if !empty {
            preset.kit.drums.push((pos.to_owned(), value.clone()));
        }
        preset.kit.drums.retain(|(_, c)| !c.is_empty());
    }
}

/// Everything the translator reads about the kit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kit {
    pub soundlib: String,
    /// Linear.
    pub mastervol: Option<f64>,
    pub positions: Vec<KitPosition>,
    pub pads: Vec<KitPad>,
    pub groups: Vec<PadGroup>,
    pub mics: Vec<Mic>,
    pub mixer: Mixer,
    /// Close mics of every position the library has: a sound in one of
    /// them that is not its own position's is bleed.
    pub close_mics: Vec<String>,
    /// Internal notes driven by a controller (`n 132 132 CC1`).
    pub controlled: Vec<(u16, u8)>,
    /// `(pad_name, soundsource)` redirects declared in `padconf` (e.g. `TailMute`
    /// tail pads whose audio comes from a muted cymbal pad).
    pub pad_sources: Vec<(String, String)>,
    pub instrument_groups: Vec<InstGroup>,
    /// Hi-hat splash trigger (`HatsSplash <on> <sensitivity>`).
    pub hats_splash: Option<(bool, f64)>,
    /// Hi-hat pedal mode (`HatsPedalMode`).
    pub hats_pedal_mode: Option<String>,
    /// Kit entries that name nothing in the library, for diagnostics.
    pub missing: Vec<String>,
    pub unknown: Unknowns,
}

/// A library's configs, parsed once.
#[derive(Clone, Debug, Default)]
pub struct LibraryConf {
    pub uber: config::Uber,
    pub padconf: PadConf,
    pub mics: Vec<Mic>,
    pub instrument_groups: Vec<InstGroup>,
    pub unknown: Unknowns,
}

impl LibraryConf {
    /// Parses `lib`'s configs.
    ///
    /// # Errors
    /// A config's structure error, with its file name.
    pub fn read(lib: &Library) -> Result<Self, String> {
        let parse = |name: &str| lib.parse(name).map_err(|e| format!("{name}: {e}"));
        let mut unknown = Unknowns::default();
        let uber = config::uber(&parse("uberconf")?, &mut unknown);
        let padconf_file = uber
            .padconfigs
            .first()
            .map_or_else(|| "padconf".to_owned(), |(_, f)| f.clone());
        let padconf = config::padconf(&parse(&padconf_file)?, &mut unknown);
        let mics = config::mics(&parse("micconf")?, &mut unknown);
        let instrument_groups =
            config::instrument_groups(&parse("instrumentgroups")?, &mut unknown);
        Ok(Self {
            uber,
            padconf,
            mics,
            instrument_groups,
            unknown,
        })
    }
}

fn lookup<'a>(table: &'a [(String, String)], name: Option<&str>) -> Option<&'a str> {
    name.and_then(|n| table.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)))
        .or_else(|| table.first())
        .map(|(_, code)| code.as_str())
}

/// One filled position before its pads are laid out.
struct Filled<'a> {
    lib: &'a LibraryConf,
    position: &'a Position,
    code: String,
    drum: String,
    /// The preset's sticks or kick tool name.
    tool: Option<String>,
    /// The preset's own pad laws.
    pads: Vec<(String, PadLaws)>,
    aliases: Vec<(String, Vec<u16>)>,
    laylim: Option<Vec<i32>>,
    /// X-pad index when this position came from an `instbox`/`xpad`.
    xpad_index: Option<u32>,
    /// Source library ID when from an `instbox`/`xpad`.
    soundlib: Option<String>,
    /// `reverse` flag on the `uberconf` drum entry.
    reverse_drum: bool,
    /// Mic remappings (`source_mic -> target_mic`) for cross-library X-drums.
    mic_remap: BTreeMap<String, String>,
    /// `stack` / `stacku` / `istack` links originating from this box.
    stacks: Vec<config::StackLink>,
}

/// Resolves a box's `micmap` / `mastermics` into a `source -> target` mic name
/// table against the main library's `mics`.
#[must_use]
pub fn resolve_mic_remap(b: &InstBox, main_mics: &[Mic]) -> BTreeMap<String, String> {
    let mut remap = BTreeMap::new();
    for m in &b.micmap {
        if let Some(target) = &m.target_name {
            if !target.is_empty() {
                remap.insert(m.source.clone(), target.clone());
                if m.stereo {
                    remap.insert(format!("{}R", m.source), format!("{target}R"));
                }
            }
        } else if let Some(idx) = m.target_index
            && idx >= 0
        {
            let target = b
                .mastermics
                .iter()
                .find(|mm| mm.index == idx)
                .map(|mm| mm.mic.as_str())
                .or_else(|| main_mics.get(idx as usize).map(|mc| mc.name.as_str()));
            if let Some(target) = target {
                remap.insert(m.source.clone(), target.to_owned());
                if m.stereo {
                    remap.insert(format!("{}R", m.source), format!("{target}R"));
                }
            }
        }
    }
    remap
}

fn remap_mic(name: &str, remap: &BTreeMap<String, String>) -> String {
    if let Some(target) = remap.get(name) {
        return target.clone();
    }
    if let Some(base) = name.strip_suffix('R')
        && let Some(target) = remap.get(base)
    {
        return format!("{target}R");
    }
    name.to_owned()
}

fn remap_pad_laws(laws: &mut PadLaws, remap: &BTreeMap<String, String>) {
    if remap.is_empty() {
        return;
    }
    for list in [
        &mut laws.usemic,
        &mut laws.closemic,
        &mut laws.mutemic,
        &mut laws.phasemic,
    ]
    .into_iter()
    .flatten()
    {
        for m in list.iter_mut() {
            *m = remap_mic(m, remap);
        }
    }
    for (m, _) in &mut laws.leakvolume {
        *m = remap_mic(m, remap);
    }
}

/// Builds the kit `preset` plays from `lib`.
#[must_use]
pub fn build(lib: &LibraryConf, preset: &Preset) -> Kit {
    build_with_libraries(lib, &BTreeMap::new(), preset)
}

/// Builds the kit `preset` plays from `main` plus any extra libraries keyed by
/// library ID (case-insensitive) for cross-library `instbox` / `xpad` drums.
#[must_use]
pub fn build_with_libraries(
    main: &LibraryConf,
    extras: &BTreeMap<String, &LibraryConf>,
    preset: &Preset,
) -> Kit {
    let mut kit = Kit {
        soundlib: preset.soundlib.clone(),
        mastervol: preset.mastervol.or(main.padconf.mastervolume),
        groups: main.padconf.groups.clone(),
        mics: main.mics.clone(),
        mixer: preset.mixer.clone(),
        close_mics: main
            .uber
            .positions
            .iter()
            .flat_map(|p| p.close.iter().cloned())
            .collect(),
        pad_sources: main
            .padconf
            .pads
            .iter()
            .filter_map(|(name, laws)| {
                laws.soundsource
                    .as_ref()
                    .map(|src| (name.clone(), src.clone()))
            })
            .collect(),
        instrument_groups: main.instrument_groups.clone(),
        hats_splash: preset.hats_splash,
        hats_pedal_mode: preset.hats_pedal_mode.clone(),
        unknown: main.unknown.clone(),
        ..Kit::default()
    };
    let lookup_lib = |id: Option<&str>| -> &LibraryConf {
        let Some(id) = id else {
            return main;
        };
        if id.is_empty() || id.eq_ignore_ascii_case(&preset.soundlib) {
            return main;
        }
        extras
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(id))
            .map_or(main, |(_, v)| *v)
    };
    for (internal, ins) in &preset.midi {
        for i in ins {
            if let NoteIn::Controller(cc) = i {
                kit.controlled.push((*internal, *cc));
            }
        }
    }
    let mut filled: Vec<Filled<'_>> = Vec::new();
    for (pos, code) in &preset.kit.drums {
        let Some(p) = main
            .uber
            .positions
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(pos))
        else {
            kit.missing.push(format!("position {pos}"));
            continue;
        };
        let Some(d) = p.drums.iter().find(|d| d.code.eq_ignore_ascii_case(code)) else {
            kit.missing.push(format!("drum {code} in {pos}"));
            continue;
        };
        let tool = if p.kicktool {
            preset.kit.kicktool.clone()
        } else {
            preset.kit.sticks.clone()
        };
        let laylim = preset
            .laylims
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(pos))
            .map(|(_, v)| v.clone());
        filled.push(Filled {
            lib: main,
            position: p,
            code: d.code.clone(),
            drum: d.id.clone(),
            tool,
            pads: preset.pads.clone(),
            aliases: main.padconf.aliases.clone(),
            laylim,
            xpad_index: None,
            soundlib: None,
            reverse_drum: d.flags.iter().any(|f| f.eq_ignore_ascii_case("reverse")),
            mic_remap: BTreeMap::new(),
            stacks: Vec::new(),
        });
    }
    // The tool another box of the same kind (kick or sticks) is played with.
    let box_tool = |kick: bool| {
        preset.boxes.iter().find_map(|b| {
            let (_, tool) = b.drum.as_ref()?;
            let box_lib = lookup_lib(b.soundlib.as_deref());
            let p = box_lib
                .uber
                .positions
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(&b.position))?;
            (p.kicktool == kick && !tool.is_empty()).then(|| tool.clone())
        })
    };
    for b in &preset.boxes {
        let box_lib = lookup_lib(b.soundlib.as_deref());
        let Some(p) = box_lib
            .uber
            .positions
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(&b.position))
        else {
            kit.missing.push(format!("position {}", b.position));
            continue;
        };
        let Some((drum, tool)) = &b.drum else {
            continue;
        };
        let mic_remap = resolve_mic_remap(b, &main.mics);
        // Any unmapped mic from an extra library gets its own X-mic channel so
        // the translator creates a bus for it.
        if !std::ptr::eq(box_lib, main) {
            for mic in &box_lib.mics {
                let target = remap_mic(&mic.name, &mic_remap);
                if !kit.mics.iter().any(|m| m.name == target) {
                    let mut m = mic.clone();
                    m.name = target;
                    kit.mics.push(m);
                }
            }
            for c in &p.close {
                kit.close_mics.push(remap_mic(c, &mic_remap));
            }
        }
        let laylim = b.laylims.first().map(|(_, v)| v.clone());
        let mut aliases = box_lib.padconf.aliases.clone();
        aliases.retain(|(pad, _)| !b.aliases.iter().any(|(p, _)| p == pad));
        aliases.extend(b.aliases.iter().cloned());
        let matched = p
            .drums
            .iter()
            .find(|d| d.id.eq_ignore_ascii_case(drum) || d.code.eq_ignore_ascii_case(drum));
        let (code, drum_id, reverse_drum) = match matched {
            Some(d) => (
                d.code.clone(),
                d.id.clone(),
                d.flags.iter().any(|f| f.eq_ignore_ascii_case("reverse")),
            ),
            None => (drum.clone(), drum.clone(), false),
        };
        filled.push(Filled {
            lib: box_lib,
            position: p,
            code,
            drum: drum_id,
            tool: if tool.is_empty() {
                box_tool(p.kicktool)
            } else {
                Some(tool.clone())
            },
            pads: b.pads.clone(),
            aliases,
            laylim,
            xpad_index: b.xpad_index,
            soundlib: b.soundlib.clone(),
            reverse_drum,
            mic_remap,
            stacks: b.stacks.clone(),
        });
    }
    kit.close_mics.sort();
    kit.close_mics.dedup();

    // Track (xpad_index, pad_idx) for `stack` and `midinode` resolution.
    let mut pad_xpad: Vec<Option<u32>> = Vec::new();
    let mut all_stacks: Vec<(Option<u32>, config::StackLink)> = Vec::new();

    for f in filled {
        let Filled {
            lib,
            position: p,
            code,
            drum,
            tool: tool_name,
            pads: preset_pads,
            aliases,
            laylim,
            xpad_index,
            soundlib,
            reverse_drum,
            mic_remap,
            stacks,
        } = f;
        for s in stacks {
            all_stacks.push((xpad_index, s));
        }
        let index = kit.positions.len();
        let usage = if xpad_index.is_none() {
            preset
                .usage
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(&p.name))
                .map(|(_, u)| u.clone())
        } else {
            None
        };
        let close: Vec<String> = p.close.iter().map(|c| remap_mic(c, &mic_remap)).collect();
        kit.positions.push(KitPosition {
            name: p.name.clone(),
            code,
            drum: drum.clone(),
            soundlib,
            xpad_index,
            close,
            laylim,
            usage,
        });
        let table = if p.kicktool {
            &lib.uber.kicktools
        } else {
            &lib.uber.sticks
        };
        let kit_tool = p
            .tool
            .clone()
            .or_else(|| lookup(table, tool_name.as_deref()).map(str::to_owned))
            .unwrap_or_default();
        let base = if p.number.bytes().all(|b| b.is_ascii_digit()) {
            format!("{drum}_{}", p.number)
        } else {
            drum.clone()
        };
        let bleed = if xpad_index.is_none() {
            preset
                .bleed
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(&p.name))
                .map(|(_, levels)| PadLaws {
                    leakvolume: levels.clone(),
                    ..PadLaws::default()
                })
        } else {
            None
        };
        for pd in &p.pads {
            let mut laws = lib.padconf.laws(&pd.name);
            if let Some(bleed) = &bleed {
                config::overlay(&mut laws, bleed);
            }
            if let Some((_, own)) = preset_pads.iter().find(|(n, _)| *n == pd.name) {
                config::overlay(&mut laws, own);
            }
            if reverse_drum && laws.reverse.is_none() {
                laws.reverse = Some(true);
            }
            remap_pad_laws(&mut laws, &mic_remap);
            let tool = pd.tool.as_deref().unwrap_or(&kit_tool);
            let hit = pd.art.as_ref().map(|art| format!("{base}_{tool}_{art}"));
            let internal: Vec<u16> = aliases
                .iter()
                .filter(|(n, _)| *n == pd.name)
                .flat_map(|(_, v)| v.iter().copied())
                .collect();
            let notes = midi_notes(&internal, preset);
            kit.pads.push(KitPad {
                name: pd.name.clone(),
                position: index,
                hit,
                laws,
                notes,
                internal,
            });
            pad_xpad.push(xpad_index);
        }
    }

    // Apply SD3 `stack` / `stacku` / `istack` links: stacked pads inherit the
    // host pad's MIDI trigger notes so they sound together on the host key.
    for (_, link) in &all_stacks {
        let host_notes: Vec<u8> = kit
            .pads
            .iter()
            .zip(&pad_xpad)
            .find(|(p, x)| p.name == link.host_pad && (**x == Some(link.host_xpad) || x.is_none()))
            .map(|(p, _)| p.notes.clone())
            .unwrap_or_default();
        if host_notes.is_empty() {
            continue;
        }
        for (p, x) in kit.pads.iter_mut().zip(&pad_xpad) {
            if p.name == link.target_pad && (*x == Some(link.target_xpad) || x.is_none()) {
                for &n in &host_notes {
                    if !p.notes.contains(&n) {
                        p.notes.push(n);
                    }
                }
                p.notes.sort_unstable();
            }
        }
    }

    // Apply SD2 `midinode` routing (`CombinedPresets`): `m "<name>" <note>`
    // triggers every target (`n <internal>` on main kit or `x <idx> n <internal>`).
    for node in &preset.midinodes {
        if node.triggers.is_empty() {
            continue;
        }
        for target in &node.targets {
            for (p, x) in kit.pads.iter_mut().zip(&pad_xpad) {
                let x_match = match target.xpad {
                    None => x.is_none(),
                    Some(idx) => *x == Some(idx),
                };
                if x_match && p.internal.contains(&target.internal) {
                    for &note in &node.triggers {
                        if !p.notes.contains(&note) {
                            p.notes.push(note);
                        }
                    }
                    p.notes.sort_unstable();
                }
            }
        }
    }

    kit
}

/// The MIDI notes that reach `internal` notes. A `midi` line `n k a b c`
/// sends notes `a b c` to internal `k`; a note no line lists reaches the
/// internal note of its own number. Internal notes above 127 are virtual.
#[must_use]
pub fn midi_notes(internal: &[u16], preset: &Preset) -> Vec<u8> {
    let listed = |n: u16| {
        preset
            .midi
            .iter()
            .any(|(_, ins)| ins.contains(&NoteIn::Note(n)))
    };
    let mut out: Vec<u8> = Vec::new();
    for &k in internal {
        if let Some((_, ins)) = preset.midi.iter().find(|(i, _)| *i == k) {
            out.extend(ins.iter().filter_map(|i| match i {
                NoteIn::Note(n) => u8::try_from(*n).ok().filter(|n| *n < 128),
                NoteIn::Controller(_) => None,
            }));
        } else if !listed(k) {
            out.extend(u8::try_from(k).ok().filter(|n| *n < 128));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::parse;

    fn lib() -> LibraryConf {
        let mut u = Unknowns::default();
        let uber = config::uber(
            &parse(
                "sticks {\nDrumsticks DS\nBrushes VI\n}\nkicktools {\nFelt FK\n}\npositions {\n\
                 Kick 01 {\nkicktool\nclose Kick\n1822GMS KD01 \"k\"\npads {\nkickR FH_R Hit\n}\n}\n\
                 Ride1 ANY {\nclose Oh\n20R RI01_02 \"r\"\npads {\nride1 RD_R Bow\nride1T none \"Trig\"\n}\n}\n\
                 Hats 01 {\nclose Hats\n14HHX HA01 \"h\"\npads {\nhatsPL CL_L \"Pedal\" tool PL\n}\n}\n}\n",
            )
            .unwrap(),
            &mut u,
        );
        let padconf = config::padconf(
            &parse("defaultpad {\nmaxpoly 4\n}\nalias kickR 36 34 35\nalias ride1 51\nalias ride1T 130\nalias hatsPL 44\n").unwrap(),
            &mut u,
        );
        LibraryConf {
            uber,
            padconf,
            ..LibraryConf::default()
        }
    }

    #[test]
    fn hit_names_follow_position_tool_and_pad() {
        let preset = config::preset(
            &parse(
                "HQ {\nsoundlib \"SL-X\"\n}\ndrums {\nsticks \"Brushes\"\nkicktool \"Felt\"\nKick 1822GMS\nRide1 20R\nHats 14HHX\nTom9 nothing\n}\n\
                 midi {\nn 36 36 34\nn 51 51 30\n}\n",
            )
            .unwrap(),
            &mut Unknowns::default(),
        );
        let kit = build(&lib(), &preset);
        let hits: Vec<_> = kit
            .pads
            .iter()
            .map(|p| (p.name.as_str(), p.hit.as_deref()))
            .collect();
        assert_eq!(
            hits,
            [
                ("kickR", Some("KD01_01_FK_FH_R")),
                ("ride1", Some("RI01_02_VI_RD_R")),
                ("ride1T", None),
                ("hatsPL", Some("HA01_01_PL_CL_L")),
            ]
        );
        assert_eq!(kit.missing, ["position Tom9"]);
        // Internal 34 is taken by line 36's input; internal 35 is listed by
        // no line, so note 35 reaches it.
        assert_eq!(kit.pads[0].notes, [34, 35, 36]);
        assert_eq!(kit.pads[1].notes, [30, 51]);
        assert!(kit.pads[2].notes.is_empty());
        assert_eq!(kit.pads[0].laws.maxpoly, Some(4));
    }

    /// A swap on an `.sd3p` edits its boxes only (the drum plays once), and
    /// a position no box held takes the tool the preset plays its kind with.
    #[test]
    fn a_drum_swap_on_boxes_plays_once_with_the_kinds_tool() {
        let mut u = Unknowns::default();
        let uber = config::uber(
            &parse(
                "sticks {\nDrumsticks DS\n}\nkicktools {\nBeater BT\nFelt FK\n}\npositions {\n\
                 Kick 01 {\nkicktool\nclose Kick\n22K KD01 \"k\"\n24K KD02 \"k2\"\npads {\nkickR FH_R Hit\n}\n}\n\
                 Kick2 02 {\nkicktool\nclose Kick2\n20K KD03 \"k3\"\npads {\nkick2R FH_R Hit\n}\n}\n}\n",
            )
            .unwrap(),
            &mut u,
        );
        let lib = LibraryConf {
            uber,
            ..LibraryConf::default()
        };
        let mut preset = config::preset(
            &parse("instbox 0 {\nxpad 0 L {\npos Kick\n}\ndrum KD01 Felt\n}\n").unwrap(),
            &mut u,
        );
        let overrides = BTreeMap::from([
            (format!("{DRUM_OPTION_PREFIX}Kick"), "24K".to_owned()),
            (format!("{DRUM_OPTION_PREFIX}Kick2"), "20K".to_owned()),
        ]);
        apply_overrides(&mut preset, &overrides);
        let kit = build(&lib, &preset);
        let hits: Vec<_> = kit
            .pads
            .iter()
            .map(|p| p.hit.clone().unwrap_or_default())
            .collect();
        let felt = &lib.uber.kicktools[1].1;
        assert_eq!(
            hits,
            [
                format!("KD02_01_{felt}_FH_R"),
                format!("KD03_02_{felt}_FH_R")
            ]
        );
    }
}
