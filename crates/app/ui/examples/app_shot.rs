//! The editor drawn headless on a specimen, state by state, clicked with
//! the pointer as a user would. Saves `<out>/<state>-<width>.png` and prints
//! one JSON line per state: what a frame costs when one is due, and how
//! many frames its motion runs before the editor is idle again (and stops
//! drawing). `cargo run --release -p kontra-ui --example app_shot -- <out>`

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Instant;

use kontra_protocol::edit::{EditScope, EditorRack};
use kontra_ui::Pictures;
use kontra_ui::app::{
    self, Action, App, Envelope, Face, Filter, Format, Library, Part, PartTab, Pass, Sound, Stats,
    Zone,
};
use morf::prelude::{Button, Buttons, Input, PointerInput, Size, Ui, Vec2};
use morf_kit_shell::ShellModal;

/// This thread's CPU time where Linux reports it, else the wall clock: a
/// frame's cost on a busy machine is what it ran, not what it waited.
enum Cpu {
    Thread(u64),
    Wall(Instant),
}

impl Cpu {
    fn thread_ns() -> Option<u64> {
        let s = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
        s.split_whitespace().next()?.parse().ok()
    }
    fn now() -> Self {
        Self::thread_ns().map_or_else(|| Self::Wall(Instant::now()), Self::Thread)
    }
    fn elapsed_us(&self) -> u128 {
        match self {
            Self::Thread(t) => {
                u128::from(Self::thread_ns().unwrap_or(*t).saturating_sub(*t) / 1000)
            }
            Self::Wall(t) => t.elapsed().as_micros(),
        }
    }
}

#[path = "../tests/common/snapshot.rs"]
mod snapshot;

struct Shot {
    ui: Ui,
    app: App,
    size: (u16, u16),
    /// Window points per layout point: 1 lays out at the window's size;
    /// `KONTRA_SHOT_FIT` draws the old model, a 1180×780 tree zoomed to fit.
    zoom: f64,
    out: PathBuf,
    actions: Vec<Action>,
}

impl Shot {
    /// One frame; its cost in µs and whether motion is still running.
    fn frame(&mut self, mut input: Input) -> Result<(u128, bool), Box<dyn Error>> {
        let t = Cpu::now();
        // As the editor does each frame: take in the covers and face pictures decoded since.
        let mut decoding = self.app.covers.as_mut().is_some_and(|c| {
            c.poll();
            c.pending() > 0
        });
        for part in &mut self.app.parts {
            if let Some(face) = part.face.as_mut() {
                face.pictures.poll();
                decoding |= face.pictures.pending() > 0;
            }
        }
        let was_down = self.ui.last_buttons().primary;
        if input.pointer.pressed.is_none() && !was_down && input.pointer.down.primary {
            input.pointer.pressed = Some(Button::Primary);
        }
        if input.pointer.released.is_none() && was_down && !input.pointer.down.primary {
            input.pointer.released = Some(Button::Primary);
        }
        let size = Size::new(
            (f64::from(self.size.0) / self.zoom) as f32,
            (f64::from(self.size.1) / self.zoom) as f32,
        );
        self.ui.begin_frame(input, size, 1. / 60.);
        let r = app::view(&mut self.ui, &mut self.app);
        self.actions.extend(r.changed);
        let f = self.ui.end_frame(r.el);
        Ok((t.elapsed_us(), f.animating || decoding))
    }

    fn wait_pictures(&mut self) -> Result<(), Box<dyn Error>> {
        let deadline = Instant::now() + std::time::Duration::from_secs(15);
        loop {
            let (_, animating) = self.frame(Input::default())?;
            let pending = self
                .app
                .parts
                .iter()
                .filter_map(|p| p.face.as_ref())
                .any(|f| f.pictures.pending() > 0);
            if !pending && !animating {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Ok(());
            }
            std::thread::yield_now();
        }
    }

    /// Frames until nothing moves: the ones an action costs after it.
    fn settle(&mut self) -> Result<usize, Box<dyn Error>> {
        for n in 0..240 {
            if !self.frame(Input::default())?.1 {
                return Ok(n);
            }
        }
        Ok(240)
    }

    fn click(&mut self, id: &str) -> Result<(), Box<dyn Error>> {
        let at = self
            .ui
            .rect(id)
            .map(|r| Vec2::new(r.x + r.w / 2., r.y + r.h / 2.))
            .ok_or_else(|| format!("no {id} on screen"))?;
        for (down, pressed, released) in [
            (Buttons::PRIMARY, Some(Button::Primary), None),
            (Buttons::default(), None, Some(Button::Primary)),
        ] {
            let pointer = PointerInput {
                pos: Some(at),
                down,
                pressed,
                released,
                ..Default::default()
            };
            self.frame(Input {
                pointer,
                ..Default::default()
            })?;
        }
        self.settle()?;
        Ok(())
    }

    /// Median cost of a frame that scrolls `id` by a wheel notch, as the
    /// user does scrolling it: `{"state":"<id>-scroll","frame_us":..}`.
    fn scroll(&mut self, id: &str) -> Result<(), Box<dyn Error>> {
        let r = self.ui.rect(id).ok_or("no scroller")?;
        let at = Vec2::new(r.x + r.w / 2., r.y + 40.);
        let mut costs = Vec::new();
        for i in 0..60 {
            let pointer = PointerInput {
                pos: Some(at),
                ..Default::default()
            };
            let dy = if i < 30 { 40. } else { -40. };
            let input = Input {
                pointer,
                wheel: Vec2::new(0., dy),
                ..Default::default()
            };
            costs.push(self.frame(input)?.0);
        }
        costs.sort_unstable();
        let frame_us = costs.get(costs.len() / 2).copied().unwrap_or(0);
        let min_us = costs.first().copied().unwrap_or(0);
        println!(
            "{{\"state\":\"{id}-scroll\",\"width\":{},\"frame_us\":{frame_us},\"min_us\":{min_us}}}",
            self.size.0
        );
        Ok(())
    }

    fn save(&mut self, state: &str) -> Result<(), Box<dyn Error>> {
        let settle = self.settle()?;
        let mut costs: Vec<u128> = (0..20)
            .map(|_| self.frame(Input::default()).map(|f| f.0))
            .collect::<Result<_, _>>()?;
        costs.sort_unstable();
        let (w, h) = self.size;
        let file = self.out.join(format!("{state}-{w}.png"));
        save(&file, w, h, &paint(&self.ui, w, h, self.zoom)?)?;
        let frame_us = costs.get(costs.len() / 2).copied().unwrap_or(0);
        println!(
            "{{\"state\":{state:?},\"width\":{w},\"frame_us\":{frame_us},\"settle_frames\":{settle},\"shot\":{file:?}}}"
        );
        Ok(())
    }
}

fn specimen() -> App {
    let art: Vec<String> = std::env::var("KONTRA_SHOT_ART")
        .map(|v| {
            v.split(':')
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let library = |name: &str, format, presets: &[&str], starred| Library {
        name: name.into(),
        format,
        presets: presets.iter().map(|p| (*p).to_owned()).collect(),
        starred,
        ..Library::default()
    };
    let mut app = App {
        libraries: vec![
            library("Afflatus Chapter II Brass", Format::Kontakt, &["Instruments/2 Horns KS", "Instruments/4 Horns KS", "Instruments/Solo Trumpet KS", "Presets/Warm/Tubas Slides"], true),
            library("ANALOG STRINGS", Format::Kontakt, &["ANALOG STRINGS"], false),
            library("Areia", Format::Kontakt, &["01 Areia - 16 Violins - Core Techniques", "02 Areia - 12 Violas"], false),
            library("Conflux", Format::Kontakt, &["Conflux"], true),
            library("Una Corda", Format::Kontakt, &["Una Corda Cotton", "Una Corda Felt"], false),
            library("Falcon Factory", Format::Uvi, &["Analog Pad", "Glass Keys"], false),
        ],
        recent: vec![(0, 0), (2, 0), (4, 0)],
        stats: Stats { cpu: 3., peak: 9., voices: 12, ram_mb: 412, samples_mb: 180, disk_mbs: 1.4, cache_mb: 128 },
        level: 0.4,
        report: vec![
            "Areia 16 Violins: the convolution reverb's impulse is not in the library\nThe library names Hall.wav in its reverb, and no file of that name ships with it; the dry signal plays.".into(),
            "2 Horns KS: script line 912 asks for an unknown effect's display\nget_engine_par_disp on slot 3 names no effect; Kontakt answers an empty text and so does KONTRA.".into(),
        ],
        // As a tester's Settings showed them: long summaries, warnings.
        folders: vec![
            app::LibraryFolder {
                path: "/mnt/vst/NI".into(),
                status: "108 libraries found \u{b7} presets 23489 (Kontakt 23487, SoundFont 2) \u{b7} files listed 39048 \u{b7} skipped: other file types 7".into(),
                ..Default::default()
            },
            app::LibraryFolder {
                path: "/home/user/.wine/drive_c/users/user/Documents/Native Instruments".into(),
                auto: true,
                status: "0 libraries \u{2014} nothing matched \u{b7} files listed 7 \u{b7} skipped: other file types 7".into(),
                problem: true,
                ..Default::default()
            },
            app::LibraryFolder {
                path: "/mnt/vst/UVI".into(),
                status: "15 libraries found \u{b7} presets 5988 (UVI 5988) \u{b7} files listed 40 \u{b7} skipped: other file types 1".into(),
                ..Default::default()
            },
            app::LibraryFolder {
                path: "/mnt/archive/music/misc VST/FM banks/fmB patches/RO M/Factory Presets From Yamaha Synths".into(),
                auto: true,
                status: "2 libraries found \u{b7} presets 8 (Kontakt 6, SoundFont 2) \u{b7} files listed 11420 \u{b7} skipped: other file types 11412".into(),
                ..Default::default()
            },
            app::LibraryFolder {
                path: "/mnt/external/cloud/music/projects/other/2026/paracetamol_new".into(),
                auto: true,
                status: "not found".into(),
                hint: Some("Check the folder's permissions; an NTFS/exFAT drive needs mounting with uid=<you> (or the permissions option).".into()),
                problem: true,
                ..Default::default()
            },
            app::LibraryFolder {
                path: "/mnt/external/cloud/uni work/Berklee College Of Music/5th Semester/EP-322 - Advanced Sound Design Techniques/Final Project Sound".into(),
                auto: true,
                status: "10 libraries found \u{b7} presets 16 (Kontakt 16) \u{b7} files listed 86 \u{b7} skipped: other file types 70".into(),
                ..Default::default()
            },
            app::LibraryFolder {
                path: "/mnt/external/cloud/uni work/Berklee College Of Music/6th Semester/EP-353 - Programming Audio Applications".into(),
                auto: true,
                status: "3 libraries found \u{b7} presets 1560 (SoundFont 1560) \u{b7} files listed 168 \u{b7} skipped: other file types 160".into(),
                ..Default::default()
            },
        ],
        build: app::Build {
            version: "0.6.24",
            revision: "e4e1173bf",
            built: "2026-11-24 15:30 UTC",
            target: "x86_64-unknown-linux-gnu",
            formats: "CLAP · VST3 · Standalone",
            changelog: include_str!("../../../../CHANGELOG.md"),
        },
        master_level: [0.62, 0.58],
        console: sample_console(),
        channel_levels: sample_channel_levels(),
        // Real cover pictures to judge the tiles by: `KONTRA_SHOT_ART` lists
        // PNG paths (`:`-separated), handed out one per library in turn.
        covers: (!art.is_empty()).then(|| {
            Pictures::new(Box::new(|p: &str| std::fs::read(p).ok()))
        }),
        ..App::default()
    };
    for (l, a) in app.libraries.iter_mut().zip(art.iter().cycle()) {
        l.art = vec![a.clone()];
    }
    app
}

fn sample_channel_levels() -> [[f64; 2]; kontra_protocol::MIXER_CHANNELS] {
    let mut levels = [[0.0; 2]; kontra_protocol::MIXER_CHANNELS];
    levels[0] = [0.64, 0.59];
    levels[1] = [0.42, 0.48];
    levels
}

fn sample_console() -> kontra_protocol::mixer::ConsoleMixer {
    use kontra_protocol::mixer::{
        ChannelRoute, ConsoleChannel, ConsoleMixer, FxParam, InsertSlot, SlotChoice,
    };
    let kinds = [
        "Compressor",
        "EQ",
        "Filter",
        "Reverb",
        "Delay",
        "Limiter",
        "Saturator",
        "Chorus",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, name)| SlotChoice {
        ty: i as u16,
        name: name.to_owned(),
        empty: false,
    })
    .collect();
    let comp_params = vec![
        FxParam {
            id: 0,
            name: "Threshold".into(),
            norm: 0.65,
            default_norm: 0.75,
            display: "-18.0 dB".into(),
        },
        FxParam {
            id: 1,
            name: "Ratio".into(),
            norm: 0.42,
            default_norm: 0.25,
            display: "4.0:1".into(),
        },
        FxParam {
            id: 2,
            name: "Attack".into(),
            norm: 0.28,
            default_norm: 0.2,
            display: "8.5 ms".into(),
        },
        FxParam {
            id: 3,
            name: "Release".into(),
            norm: 0.48,
            default_norm: 0.35,
            display: "120 ms".into(),
        },
        FxParam {
            id: 4,
            name: "Knee".into(),
            norm: 0.35,
            default_norm: 0.25,
            display: "4.0 dB".into(),
        },
        FxParam {
            id: 5,
            name: "Makeup".into(),
            norm: 0.52,
            default_norm: 0.33,
            display: "+2.5 dB".into(),
        },
        FxParam {
            id: 6,
            name: "Mix".into(),
            norm: 0.85,
            default_norm: 1.0,
            display: "85%".into(),
        },
        FxParam {
            id: 7,
            name: "Output".into(),
            norm: 0.75,
            default_norm: 0.75,
            display: "0.0 dB".into(),
        },
    ];
    ConsoleMixer {
        channels: vec![
            ConsoleChannel {
                index: 0,
                name: "Ch 1".into(),
                visible: true,
                volume_db: -1.5,
                pan: 0.0,
                route: ChannelRoute::Master,
                inserts: vec![
                    InsertSlot {
                        slot: 0,
                        name: "Compressor".into(),
                        empty: false,
                        bypassed: false,
                        rack: None,
                        from: String::new(),
                        params: comp_params,
                    },
                    InsertSlot {
                        slot: 1,
                        name: "EQ".into(),
                        empty: false,
                        bypassed: false,
                        rack: None,
                        from: String::new(),
                        params: vec![
                            FxParam {
                                id: 0,
                                name: "Low Freq".into(),
                                norm: 0.22,
                                default_norm: 0.2,
                                display: "110 Hz".into(),
                            },
                            FxParam {
                                id: 1,
                                name: "Low Gain".into(),
                                norm: 0.58,
                                default_norm: 0.5,
                                display: "+2.5 dB".into(),
                            },
                        ],
                    },
                    InsertSlot {
                        slot: 2,
                        name: "Delay".into(),
                        empty: false,
                        bypassed: false,
                        rack: None,
                        from: String::new(),
                        params: Vec::new(),
                    },
                    InsertSlot {
                        slot: 3,
                        name: "Reverb".into(),
                        empty: false,
                        bypassed: true,
                        rack: None,
                        from: String::new(),
                        params: Vec::new(),
                    },
                    InsertSlot {
                        slot: 4,
                        name: "Limiter".into(),
                        empty: false,
                        bypassed: false,
                        rack: None,
                        from: String::new(),
                        params: Vec::new(),
                    },
                    InsertSlot {
                        slot: 5,
                        empty: true,
                        ..InsertSlot::default()
                    },
                ],
                ..ConsoleChannel::default()
            },
            ConsoleChannel {
                index: 1,
                name: "Ch 2".into(),
                visible: true,
                volume_db: -3.0,
                pan: 0.25,
                route: ChannelRoute::Direct,
                mode: kontra_protocol::mixer::ChannelMode::Mono,
                inserts: vec![
                    InsertSlot {
                        slot: 0,
                        name: "Reverb".into(),
                        empty: false,
                        bypassed: false,
                        rack: None,
                        from: String::new(),
                        params: vec![FxParam {
                            id: 0,
                            name: "Decay".into(),
                            norm: 0.52,
                            default_norm: 0.45,
                            display: "2.40 s".into(),
                        }],
                    },
                    InsertSlot {
                        slot: 1,
                        empty: true,
                        ..InsertSlot::default()
                    },
                ],
                ..ConsoleChannel::default()
            },
            ConsoleChannel {
                index: 2,
                name: "Ch 3".into(),
                visible: false,
                route: ChannelRoute::Direct,
                ..ConsoleChannel::default()
            },
        ],
        master: ConsoleChannel {
            index: 0,
            name: "Master".into(),
            visible: true,
            volume_db: 0.0,
            route: ChannelRoute::Master,
            inserts: vec![
                InsertSlot {
                    slot: 0,
                    name: "Limiter".into(),
                    empty: false,
                    bypassed: false,
                    rack: None,
                    from: String::new(),
                    params: vec![
                        FxParam {
                            id: 0,
                            name: "Input".into(),
                            norm: 0.55,
                            default_norm: 0.5,
                            display: "+3.0 dB".into(),
                        },
                        FxParam {
                            id: 1,
                            name: "Ceiling".into(),
                            norm: 0.96,
                            default_norm: 0.96,
                            display: "-0.3 dB".into(),
                        },
                    ],
                },
                InsertSlot {
                    slot: 1,
                    empty: true,
                    ..InsertSlot::default()
                },
            ],
            ..ConsoleChannel::default()
        },
        kinds,
    }
}

fn parts() -> Vec<Part> {
    let arts = [
        "Sustain · close and tree microphones, long release",
        "Staccato · short, all microphones",
        "Staccatissimo",
        "Marcato · accented attack with a longer tail",
        "Sforzando",
        "Swells · slow and fast, two layers",
        "Trills · half and whole step",
        "Rips",
        "Falls",
    ];
    vec![
        Part {
            name: "2 Horns KS".into(),
            library: "Afflatus Chapter II Brass".into(),
            channel: 1,
            output: 1,
            articulations: arts
                .iter()
                .zip(24..)
                .map(|(a, k)| ((*a).to_owned(), Some(k)))
                .collect(),
            keys: vec![(36, 84)],
            needs: vec!["A convolution impulse, Hall.wav, the library does not ship.".into()],
            info: vec![
                ("File".into(), "/path/to/Libraries/Kontakt/Afflatus Chapter II Brass/Instruments/2 Horns KS.nki".into()),
                ("Format".into(), "Kontakt 6 instrument".into()),
                ("Contents".into(), "1,204 zones · 38 groups · 1,204 samples · 2 buses".into()),
                ("Scripts".into(), "3 scripts · 212 controls · 9 articulations".into()),
            ],
            scripts: vec!["Afflatus Engine".into(), "Keyswitches".into(), "Legato".into()],
            groups: arts.iter().map(|a| (*a).to_owned()).take(4).collect(),
            zones: (0..4usize)
                .flat_map(|g| {
                    // Two velocity layers per group, each over three key splits.
                    (0..6u8).map(move |z| Zone {
                        group: g,
                        sample: format!("Horns_{g}_{}_{}.ncw", if z < 3 { "pp" } else { "ff" }, z % 3),
                        keys: (36 + 16 * (z % 3), 51 + 16 * (z % 3)),
                        velocities: if z < 3 { (1, 80) } else { (81, 127) },
                        root: 43 + 16 * (z % 3),
                        tune: f64::from(z) * 3. - 6.,
                        volume: -1.5,
                        ..Zone::default()
                    })
                })
                .collect(),
            sounds: (0..4u8)
                .map(|g| Sound {
                    envelope: Some(Envelope {
                        attack: 0.02 + 0.03 * f64::from(g),
                        hold: 0.,
                        decay: 0.6,
                        sustain: 0.7,
                        release: 0.45,
                    }),
                    filters: vec![
                        Filter { pass: Pass::Low, hz: 6000., q: 1.4, poles: 4, ..Filter::default() },
                        Filter { pass: Pass::Peak, hz: 400., q: 1., gain_db: -4., ..Filter::default() },
                        Filter { pass: Pass::HighShelf, hz: 9000., q: 0.7, gain_db: 3., ..Filter::default() },
                    ],
                    mods: vec![
                        ("Velocity".into(), "Volume".into(), "-12 dB".into()),
                        ("CC 1".into(), "Cutoff".into(), "+3 oct".into()),
                    ],
                    effects: vec!["Filter".into(), "EQ".into()],
                })
                .collect(),
            open: true,
            tab: PartTab::Articulations,
            level: vec![[0.74, 0.60], [0.70, 0.56], [0.58, 0.52], [0.32, 0.36]],
            mixer: kontra_protocol::mixer::MixerModel {
                strips: vec![
                    kontra_protocol::mixer::MixerStrip {
                        name: "Main".into(),
                        kind: kontra_protocol::mixer::StripKind::Main,
                        bus: Some(0),
                        rack: Some(kontra_protocol::mixer::MixerRack::Bus(0)),
                        meter_bus: Some(0),
                        volume_db: 0.0,
                        // The host offers one slot past every bus rack's end.
                        inserts: vec![kontra_protocol::mixer::InsertSlot {
                            slot: 0,
                            empty: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    kontra_protocol::mixer::MixerStrip {
                        name: "Close".into(),
                        kind: kontra_protocol::mixer::StripKind::Bus,
                        bus: Some(1),
                        rack: Some(kontra_protocol::mixer::MixerRack::Bus(1)),
                        meter_bus: Some(1),
                        volume_db: -2.0,
                        pan: -0.25,
                        mode: kontra_protocol::mixer::ChannelMode::Mono,
                        inserts: vec![
                            kontra_protocol::mixer::InsertSlot {
                                slot: 0,
                                name: "Channel Strip".into(),
                                ..Default::default()
                            },
                            kontra_protocol::mixer::InsertSlot {
                                slot: 1,
                                name: "Compressor".into(),
                                bypassed: true,
                                ..Default::default()
                            },
                            kontra_protocol::mixer::InsertSlot {
                                slot: 2,
                                empty: true,
                                ..Default::default()
                            },
                            // A group chain feeding the bus is listed with it.
                            kontra_protocol::mixer::InsertSlot {
                                slot: 0,
                                name: "Filter".into(),
                                rack: Some(kontra_protocol::mixer::MixerRack::Group(0)),
                                from: "Close Mics".into(),
                                ..Default::default()
                            },
                        ],
                        sends: vec![kontra_protocol::mixer::MixerSend {
                            target: kontra_protocol::mixer::SendTarget::BusSend {
                                send: 0,
                                dest_bus: 2,
                            },
                            name: "Hall".into(),
                            level_db: -12.0,
                            post_fader: true,
                        }],
                        ..Default::default()
                    },
                    kontra_protocol::mixer::MixerStrip {
                        name: "Hall".into(),
                        kind: kontra_protocol::mixer::StripKind::Aux,
                        bus: Some(2),
                        rack: Some(kontra_protocol::mixer::MixerRack::Bus(2)),
                        meter_bus: Some(2),
                        volume_db: -6.0,
                        output: 2,
                        // A rack sized to its effects, with the slot past its end.
                        inserts: vec![
                            kontra_protocol::mixer::InsertSlot {
                                slot: 0,
                                name: "Reverb".into(),
                                ..Default::default()
                            },
                            kontra_protocol::mixer::InsertSlot {
                                slot: 1,
                                empty: true,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                ],
                kinds: ["Empty", "Reverb", "Delay", "Compressor"]
                    .iter()
                    .zip(0..)
                    .map(|(name, ty)| kontra_protocol::mixer::SlotChoice {
                        ty,
                        name: (*name).into(),
                        empty: *name == "Empty",
                    })
                    .collect(),
                stems: 16,
            },
            ..Part::default()
        },
        Part {
            name: "01 Areia - 16 Violins - Core Techniques".into(),
            library: "Areia".into(),
            channel: 2,
            output: 2,
            volume: -3.5,
            pan: -0.3,
            keys: vec![(55, 100)],
            level: vec![[0.28, 0.34]],
            ..Part::default()
        },
        Part {
            name: "Una Corda Cotton".into(),
            library: "Una Corda".into(),
            output: 3,
            keys: vec![(21, 108)],
            solo: true,
            level: vec![[0.98, 0.86]],
            ..Part::default()
        },
    ]
}

fn toontrack_kit_part(preset: &Path) -> Result<Part, Box<dyn Error>> {
    let tree = kontra_face::toontrack::interface(preset, &BTreeMap::new())
        .ok_or_else(|| format!("no Toontrack kit interface for {}", preset.display()))?;
    let lib = std::sync::Mutex::new(kontra_face::Library::open(preset));
    let pictures = Pictures::new(Box::new(move |name: &str| lib.lock().ok()?.read(name)));
    let mut keys: Vec<(u8, u8)> = Vec::new();
    for &(n, _) in &tree.keybed {
        if let Some((_, hi)) = keys.last_mut().filter(|(_, hi)| *hi + 1 == n) {
            *hi = n;
        } else {
            keys.push((n, n));
        }
    }
    let name = preset.file_stem().map_or_else(
        || "Toontrack Kit".into(),
        |s| s.to_string_lossy().into_owned(),
    );
    let library = preset
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .map_or_else(|| "Toontrack".into(), |s| s.to_string_lossy().into_owned());
    Ok(Part {
        name,
        library,
        channel: 1,
        output: 1,
        keys,
        open: true,
        tab: PartTab::Interface,
        face: Some(Face {
            tree,
            pictures,
            gesture: Default::default(),
            meters: Default::default(),
        }),
        ..Part::default()
    })
}

fn shoot_kit(s: &mut Shot, preset: &Path) -> Result<(), Box<dyn Error>> {
    let part = toontrack_kit_part(preset)?;
    let snare_rect = part.face.as_ref().and_then(|f| {
        let page = f.tree.pages.first()?;
        let w = f.tree.widgets.iter().find(|w| w.name == "drum_Snare")?;
        Some((w.rect, page.size))
    });
    let swap_snare_idx = part
        .face
        .as_ref()
        .and_then(|f| f.tree.widgets.iter().position(|w| w.name == "swap_Snare"));
    s.app.parts = vec![part];
    s.app.view.browser_hidden = true;
    s.wait_pictures()?;
    s.save("kit")?;

    // Hover over the snare center to verify highlight overlay renders cleanly.
    if let Some((rect, page_size)) = snare_rect
        && let Some(surf) = s.ui.rect(kontra_ui::view::page_surface(0))
    {
        let scale = if page_size.width > 0.0 {
            f64::from(surf.w) / page_size.width
        } else {
            1.0
        };
        let pt = Vec2::new(
            surf.x + ((rect.x + rect.width * 0.5) * scale) as f32,
            surf.y + ((rect.y + rect.height * 0.5) * scale) as f32,
        );
        let input = Input {
            pointer: PointerInput {
                pos: Some(pt),
                ..Default::default()
            },
            ..Default::default()
        };
        s.frame(input.clone())?;
        s.frame(input)?;
        let (w, h) = s.size;
        let file = s.out.join(format!("kit-hover-{w}.png"));
        save(&file, w, h, &paint(&s.ui, w, h, s.zoom)?)?;
        println!("{{\"state\":\"kit-hover\",\"width\":{w},\"shot\":{file:?}}}");
    }

    // Open the snare swap menu to verify alternatives popup renders cleanly.
    if let Some(idx) = swap_snare_idx {
        let menu_id = kontra_ui::view::surface(0, idx);
        if s.click(&menu_id).is_ok() {
            let (w, h) = s.size;
            let file = s.out.join(format!("kit-swap-{w}.png"));
            save(&file, w, h, &paint(&s.ui, w, h, s.zoom)?)?;
            println!("{{\"state\":\"kit-swap\",\"width\":{w},\"shot\":{file:?}}}");
        }
    }

    // Right-click the snare in the picture: its swap menu opens, as the
    // tray's does.
    if let Some((rect, page_size)) = snare_rect
        && let Some(surf) = s.ui.rect(kontra_ui::view::page_surface(0))
    {
        let scale = if page_size.width > 0.0 {
            f64::from(surf.w) / page_size.width
        } else {
            1.0
        };
        // The snare's hit art is a ring: the top of its head is solid.
        let pos = Some(Vec2::new(
            surf.x + ((rect.x + rect.width * 0.5) * scale) as f32,
            surf.y + ((rect.y + rect.height * 0.19) * scale) as f32,
        ));
        let right = Some(Button::Secondary);
        for (down, pressed, released) in [
            (Buttons::default(), None, None),
            (Buttons::SECONDARY, right, None),
            (Buttons::default(), None, right),
            (Buttons::default(), None, None),
        ] {
            let pointer = PointerInput {
                pos,
                down,
                pressed,
                released,
                ..Default::default()
            };
            s.frame(Input {
                pointer,
                ..Default::default()
            })?;
        }
        let (w, h) = s.size;
        let file = s.out.join(format!("kit-context-{w}.png"));
        save(&file, w, h, &paint(&s.ui, w, h, s.zoom)?)?;
        println!("{{\"state\":\"kit-context\",\"width\":{w},\"shot\":{file:?}}}");
    }
    Ok(())
}

/// Every page of the editor with a group selected, then a bus, then one instrument on its own.
fn shoot_editor(size: (u16, u16), zoom: f64, out: &Path) -> Result<(), Box<dyn Error>> {
    let mut s = Shot {
        ui: kontra_ui::ui(),
        app: specimen(),
        size,
        zoom,
        out: out.to_path_buf(),
        actions: Vec::new(),
    };
    s.app.view.browser_hidden = true;
    s.app.view.keys_hidden = true;
    s.app.parts = parts();
    s.app.parts.truncate(1);
    if let Some(p) = s.app.parts.first_mut() {
        p.tab = PartTab::Editor;
        p.editor = Some(snapshot::sample_snapshot());
    }
    s.app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    s.app.view.editor_selection.active_rack = EditorRack::Group(0);
    s.settle()?;
    let pages = ["setup", "map", "fx", "mod", "macros", "script", "perf"];
    for (i, page) in pages.iter().enumerate() {
        s.click(&format!("ed-0-tabs:{i}"))?;
        s.save(&format!("edit-{page}"))?;
    }
    s.click("ed-0-tree-bus-0")?;
    for (i, page) in pages.iter().enumerate().take(4) {
        s.click(&format!("ed-0-tabs:{i}"))?;
        s.save(&format!("edit-bus-{page}"))?;
    }
    s.app.single = true;
    s.save("single")?;
    s.click("part-0-tab-Play")?;
    s.save("single-play")?;
    s.app.single = false;
    s.settle()?;
    s.click("mixer")?;
    s.click("mix-ch-0-fx-0-ui")?;
    s.save("mixer-fx")
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("usage: app_shot <out dir>")?,
    );
    std::fs::create_dir_all(&out)?;
    let fit = std::env::var_os("KONTRA_SHOT_FIT").is_some();
    let kit_preset = std::env::var_os("KONTRA_SHOT_KIT").map(PathBuf::from);
    let kit_only = std::env::var_os("KONTRA_SHOT_KIT_ONLY").is_some();
    if std::env::var_os("KONTRA_SHOT_EDITOR").is_some() {
        shoot_editor((2000, 1400), 2., &out)?;
        return shoot_editor((2560, 1640), 2., &out);
    }
    // The smallest window, the default and about 1.8× it.
    let smallest = if fit { (590, 390) } else { (940, 600) };
    for size in [smallest, (1180, 780), (2124, 1404)] {
        let zoom = if fit {
            (f64::from(size.0) / 1180.).min(f64::from(size.1) / 780.)
        } else {
            1.
        };
        let mut s = Shot {
            ui: kontra_ui::ui(),
            app: specimen(),
            size,
            zoom,
            out: out.clone(),
            actions: Vec::new(),
        };
        if kit_only {
            if let Some(preset) = kit_preset.as_deref() {
                shoot_kit(&mut s, preset)?;
            }
            continue;
        }
        let t = Instant::now();
        s.frame(Input::default())?;
        println!(
            "{{\"state\":\"first\",\"width\":{},\"first_frame_us\":{}}}",
            size.0,
            t.elapsed().as_micros()
        );
        s.save("empty")?;
        s.click("library-0")?;
        s.save("presets")?;
        s.app.scan = Some(app::ScanProgress {
            folder: "Native Instruments Komplete 15 Collector's Edition Libraries".into(),
            files: 1204,
            found: 6,
            machine: false,
        });
        s.save("scanning")?;
        s.app.scan = None;
        s.scroll("library-list")?;
        s.click("folder-Instruments")?;
        s.save("folder")?;
        s.click("preset-0")?;
        s.app.loading = Some(app::Loading::New);
        s.app.load_progress = kontra_protocol::LoadSnapshot {
            stage: kontra_protocol::LoadStage::Samples,
            percent: 76,
            bytes: 152_000_000,
            total: 283_000_000,
        };
        s.save("loading")?;
        s.app.loading = None;
        s.app.parts = parts();
        s.save("rack")?;
        for menu in [
            "part-0-channel",
            "part-0-output",
            "part-0-velocity",
            "part-0-needs",
            "part-0-more",
        ] {
            s.click(menu)?;
            s.save(menu.trim_start_matches("part-0-"))?;
            s.click(menu)?;
        }
        for (tab, name) in [("Edit", "editor"), ("Play", "play")] {
            s.click(&format!("part-0-tab-{tab}"))?;
            s.save(name)?;
        }
        s.click("mixer")?;
        {
            let rect = |id: &str| s.ui.rect(id).map(|r| (r.x, r.y, r.w, r.h));
            println!(
                "{{\"state\":\"mixer-metrics\",\"width\":{},\"height\":{},\"rack\":{:?},\"mixer_dock\":{:?},\"keyboard\":{:?}}}",
                size.0,
                size.1,
                rect("rack"),
                rect("mixer-dock"),
                rect("keyboard-bar"),
            );
        }
        s.save("mixer")?;
        s.click("mix-ch-0-fx-0-ui")?;
        s.save("mixer-fx")?;
        s.click("fx-micro-close")?;
        s.click("mix-0-expand")?;
        s.save("mixer-patch")?;
        s.click("mix-0-expand")?;
        s.click("mixer")?;
        s.click("tab-Report")?;
        s.click("report-0")?;
        s.save("report")?;
        s.click("tab-Rack")?;
        s.click("app-menu")?;
        s.save("app-menu")?;
        s.click("app-menu:0")?;
        s.save("settings")?;
        s.click("theme-accent")?;
        s.save("settings-accent-picker")?;
        s.click("theme-accent")?;
        s.click("theme-preset")?;
        s.save("settings-presets")?;
        s.click("theme-preset:1")?;
        s.save("settings-midnight")?;
        s.click("theme-reset")?;
        // Below the fold of a long folder list: open it as its button does.
        s.app.shell.open(ShellModal::About);
        s.settle()?;
        s.save("about")?;
        s.scroll("about.changelog")?;
        s.click("about.close")?;
        s.click("browser")?;
        s.save("browser-hidden")?;
        s.click("browser")?;
        // A tester's counts: the format pills wrap to a second line.
        let one = s.app.libraries.first().cloned().unwrap_or_default();
        s.app.libraries = (0..176)
            .map(|n| Library {
                format: if n < 161 {
                    Format::Kontakt
                } else {
                    Format::Uvi
                },
                ..one.clone()
            })
            .collect();
        s.app.view.library = None;
        s.settle()?;
        s.save("format-chips")?;
        if let Some(preset) = kit_preset.as_deref() {
            shoot_kit(&mut s, preset)?;
        }
        eprintln!("actions: {:?}", s.actions);
    }
    Ok(())
}

fn paint(ui: &Ui, w: u16, h: u16, zoom: f64) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut px = morf::Pixmap::new(w.into(), h.into());
    let mut raster = morf::SoftwareRenderer::new(w.into(), h.into());
    raster.set_scale(zoom as f32);
    raster.render_scene(ui.scene(), &mut px);
    Ok(px.data().to_vec())
}

fn save(file: &Path, w: u16, h: u16, rgba: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut png = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(file)?),
        w.into(),
        h.into(),
    );
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(rgba)?;
    Ok(())
}
