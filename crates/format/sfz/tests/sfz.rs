//! SFZ text to the instrument model. Sample files are silent WAVs written
//! into the target dir here, stand-ins for real ones.

use std::path::{Path, PathBuf};

use kontra_format_sfz::parse;
use kontra_ir::{self as ir, Impact, Loop, StartRule};

/// A fresh folder for one test, under the target dir.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    // Cargo keeps this folder between runs: start it empty. A folder that
    // cannot be made fails the test at its first write.
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// A silent mono WAV of `frames` frames at `path`, its folder made as needed.
fn wav(path: &Path, frames: u32) -> std::io::Result<()> {
    wav_with_smpl(path, frames, None)
}

/// A silent mono 16-bit 44.1 kHz WAV with an optional `smpl` forward loop `(start, end_inclusive)`.
fn wav_with_smpl(path: &Path, frames: u32, smpl_loop: Option<(u32, u32)>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let data_len = frames * 2;
    let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(44_100u32.to_le_bytes());
    out.extend(88_200u32.to_le_bytes());
    out.extend(2u16.to_le_bytes()); // block align
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    if let Some((start, end_inc)) = smpl_loop {
        let mut body = vec![0u8; 36];
        body.splice(28..32, 1u32.to_le_bytes());
        for word in [0u32, 0, start, end_inc, 0, 0] {
            body.extend(word.to_le_bytes());
        }
        out.extend(b"smpl");
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
    }
    let riff_size = (out.len() - 8) as u32;
    out.splice(4..8, riff_size.to_le_bytes());
    std::fs::write(path, out)
}

/// Writes a minimal FLAC header (STREAMINFO only) declaring `frames` at 48 kHz stereo.
fn flac(path: &Path, frames: u64) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let packed: u64 =
        (48_000u64 << 44) | (1u64 << 41) | (15u64 << 36) | (frames & ((1u64 << 36) - 1));
    let mut out = b"fLaC\x80\x00\x00\x22".to_vec();
    out.extend([0u8; 10]);
    out.extend(packed.to_be_bytes());
    out.extend([0u8; 16]);
    std::fs::write(path, out)
}

/// Writes a silent AIFF with `frames` at 44.1 kHz stereo.
fn aiff(path: &Path, frames: u32) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut body = b"AIFFCOMM".to_vec();
    body.extend(18u32.to_be_bytes());
    body.extend(2u16.to_be_bytes());
    body.extend(frames.to_be_bytes());
    body.extend(16u16.to_be_bytes());
    body.extend([0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]); // 44100 Hz IEEE extended
    let data_bytes = frames * 4;
    body.extend(b"SSND");
    body.extend((8 + data_bytes).to_be_bytes());
    body.resize(body.len() + 8 + data_bytes as usize, 0);
    let mut out = b"FORM".to_vec();
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    std::fs::write(path, out)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn inheritance_and_override() {
    let dir = scratch("inherit");
    wav(&dir.join("a.wav"), 1000).expect("wav");
    wav(&dir.join("b.wav"), 1000).expect("wav");
    let text = "\
<global> volume=-6 ampeg_release=0.5
<group> group=2 ampeg_attack=0.2 pan=50
<region> sample=a.wav lokey=c4 hikey=c4
<region> sample=a.wav lokey=d4 hikey=d4 volume=-3 ampeg_attack=0.3
<group> pan=-50
<region> sample=b.wav key=60
";
    let inst = parse(text, &dir);
    assert_eq!(inst.groups.len(), 3);
    let first = inst.groups.first().expect("group 0");
    let second = inst.groups.get(1).expect("group 1");
    let third = inst.groups.get(2).expect("group 2");
    assert!(near(first.envelope.attack, 0.2));
    assert!(near(second.envelope.attack, 0.3));
    assert!(near(third.envelope.attack, 0.0));
    assert!(
        near(first.envelope.release, 0.5),
        "global reaches the group"
    );
    assert!(
        near(third.envelope.release, 0.5),
        "a new group keeps global"
    );
    let z0 = first.zones.first().expect("zone");
    assert!(near(z0.volume_db, -6.0) && near(z0.pan, 0.5));
    let z1 = second.zones.first().expect("zone");
    assert!(near(z1.volume_db, -3.0), "region overrides global");
    let z2 = third.zones.first().expect("zone");
    assert!(near(z2.pan, -0.5), "new group resets pan");
    assert_eq!(z2.sample, 1, "b.wav is the second sample");
}

#[test]
fn define_and_include_expand() {
    let dir = scratch("include");
    wav(&dir.join("sub/x.wav"), 10).expect("wav");
    std::fs::write(dir.join("inc.sfz"), "<region> sample=$DIR/x.wav key=10\n").expect("inc");
    let text = "#define $DIR sub\n#include \"inc.sfz\"\n<region> sample=$DIR/x.wav key=20\n";
    let inst = parse(text, &dir);
    assert_eq!(inst.samples.len(), 1, "both regions name one file");
    assert_eq!(
        inst.samples.first().map(|s| s.file.clone()),
        Some(dir.join("sub/x.wav"))
    );
    let zones: Vec<&ir::Zone> = inst.groups.iter().flat_map(|g| &g.zones).collect();
    assert_eq!(
        zones.iter().map(|z| *z.keys.start()).collect::<Vec<_>>(),
        [10, 20]
    );
}

#[test]
fn includes_drop_a_bom_and_stay_in_the_folder() {
    let dir = scratch("include-bom");
    wav(&dir.join("x.wav"), 10).expect("wav");
    std::fs::write(
        dir.join("bom.sfz"),
        "\u{FEFF}<region> sample=x.wav key=10\n",
    )
    .expect("bom");
    let inst = parse("#include \"bom.sfz\"\n", &dir);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    assert_eq!(inst.groups.iter().map(|g| g.zones.len()).sum::<usize>(), 1);

    std::fs::write(dir.join("self.sfz"), "#include \"self.sfz\"\n").expect("self");
    let text = "#include \"../outside.sfz\"\n#include \"/etc/hosts\"\n#include \"self.sfz\"\n";
    let inst = parse(text, &dir);
    let report = format!("{:?}", inst.diagnostics);
    assert!(
        report.contains("outside the folder\", detail: \"2×"),
        "{report}"
    );
    assert!(report.contains("#include depth"), "{report}");
}

#[test]
fn sample_path_with_spaces_and_backslashes() {
    let dir = scratch("spaces");
    wav(&dir.join("Piano Set/C4 soft.wav"), 100).expect("wav");
    let text =
        "<control> default_path=Piano Set\\\n<region> sample=C4 soft.wav lokey=60 hikey=60\n";
    let inst = parse(text, &dir);
    let sample = inst.samples.first().expect("sample");
    assert_eq!(sample.file, dir.join("Piano Set/C4 soft.wav"));
    assert_eq!(sample.frames, 100, "header read from the file");
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
}

#[test]
fn key_velocity_ranges_and_keycenter() {
    let dir = scratch("ranges");
    wav(&dir.join("a.wav"), 10).expect("wav");
    let text = "\
<region> sample=a.wav key=c4
<region> sample=a.wav lokey=c3 hikey=c3 pitch_keycenter=c2 lovel=1 hivel=64 xfin_lovel=0 xfout_hivel=100
";
    let inst = parse(text, &dir);
    let zones: Vec<&ir::Zone> = inst.groups.iter().flat_map(|g| &g.zones).collect();
    let (keyed, ranged) = (
        zones.first().expect("zone 0"),
        zones.get(1).expect("zone 1"),
    );
    assert_eq!((keyed.keys.clone(), keyed.root), (60..=60, 60));
    assert_eq!(keyed.velocities, 0..=127);
    assert_eq!(
        (ranged.keys.clone(), ranged.root),
        (48..=48, 36),
        "c2 is 36"
    );
    assert_eq!(
        ranged.velocities,
        0..=100,
        "xfin_lovel=0 widens the zone down"
    );
    assert_eq!(ranged.velocity_fade, (1, 36), "fade in from 0 to lovel 1");
    assert_eq!(
        ranged.crossfades,
        vec![ir::Crossfade {
            control: ir::CrossfadeControl::Velocity,
            fade_in: Some((0, 1)),
            fade_out: Some((64, 100)),
            law: ir::CrossfadeLaw::EqualPower,
        }]
    );
}

#[test]
fn cc_crossfades_lorand_hirand_and_ampeg_delay_translate_cleanly() {
    let dir = scratch("xf_cc_rand_delay");
    wav(&dir.join("a.wav"), 10).expect("wav");
    let text = "\
<region> sample=a.wav ampeg_delay=0.05 lorand=0.0 hirand=0.5 xfin_locc1=20 xfin_hicc1=60 xfout_locc1=80 xfout_hicc1=120
<region> sample=a.wav lorand=0.5 hirand=1.0 xf_cccurve=gain xfin_locc1=60 xfin_hicc1=100
";
    let inst = parse(text, &dir);
    assert!(
        inst.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        inst.diagnostics
    );
    assert_eq!(inst.groups.len(), 2);
    assert!(near(inst.groups[0].envelope.delay, 0.05));
    assert_eq!(
        inst.groups[0].start,
        vec![(ir::Join::And, StartRule::Random { lo: 0, hi: 5000 })]
    );
    assert_eq!(
        inst.groups[1].start,
        vec![(
            ir::Join::And,
            StartRule::Random {
                lo: 5000,
                hi: 10_000
            }
        )]
    );
    assert_eq!(
        inst.groups[0].zones[0].crossfades,
        vec![ir::Crossfade {
            control: ir::CrossfadeControl::Cc(1),
            fade_in: Some((20, 60)),
            fade_out: Some((80, 120)),
            law: ir::CrossfadeLaw::EqualPower,
        }]
    );
    assert_eq!(
        inst.groups[1].zones[0].crossfades,
        vec![ir::Crossfade {
            control: ir::CrossfadeControl::Cc(1),
            fade_in: Some((60, 100)),
            fade_out: None,
            law: ir::CrossfadeLaw::Linear,
        }]
    );
}

#[test]
fn ampeg_maps_to_the_envelope() {
    let dir = scratch("ampeg");
    wav(&dir.join("a.wav"), 10).expect("wav");
    let text = "\
<region> sample=a.wav ampeg_attack=0.1 ampeg_hold=0.2 ampeg_decay=0.3 ampeg_sustain=50 ampeg_release=0.4
<region> sample=a.wav
";
    let inst = parse(text, &dir);
    let shaped = inst.groups.first().expect("group 0").envelope;
    assert!(near(shaped.attack, 0.1) && near(shaped.hold, 0.2));
    assert!(near(shaped.decay, 0.3) && near(shaped.release, 0.4));
    assert!(near(shaped.sustain, 0.5), "sustain is a percentage");
    let plain = inst.groups.get(1).expect("group 1").envelope;
    assert!(
        near(plain.sustain, 1.0) && near(plain.release, 0.001),
        "spec defaults"
    );
}

#[test]
fn velocity_tracking_defaults_to_full_on_the_squared_velocity() {
    let dir = scratch("veltrack");
    wav(&dir.join("a.wav"), 10).expect("wav");
    let inst = parse("<region> sample=a.wav seq_length=3 seq_position=2\n", &dir);
    let group = inst.groups.first().expect("group");
    assert_eq!(group.mods.len(), 1, "amp_veltrack defaults to 100");
    let ir::ModRoute {
        target: ir::ParamAddr::Volume,
        depth: intensity,
        law: ir::RouteLaw::Gain(curve),
        ..
    } = group.mods[0].route
    else {
        panic!("{:?}", group.mods[0].route);
    };
    // sfizz: half velocity plays at a quarter.
    assert_eq!(curve.gain(intensity, 0.5), 0.25);
    assert_eq!(
        group.start,
        vec![(
            ir::Join::And,
            StartRule::RoundRobin {
                scope: ir::RrScope::Key,
                position: 1,
                length: 3,
                random: false,
                no_repeat: false,
                release_redraws: false,
            }
        )]
    );
}

#[test]
fn cutoff_and_fil_type_become_a_group_filter() {
    let dir = scratch("filter");
    wav(&dir.join("a.wav"), 10).expect("wav");
    let inst = parse(
        "<region> sample=a.wav cutoff=1200 resonance=6 fil_type=hpf_2p\n",
        &dir,
    );
    assert!(inst.diagnostics.iter().all(|d| d.feature != "filter"));
    let Some(Some(effect)) = inst.groups[0].inserts.first() else {
        panic!("a filter insert");
    };
    let ir::EffectKind::Filter(f) = effect.kind else {
        panic!("{:?}", effect.kind);
    };
    assert_eq!((f.pass, f.hz, f.stages), (ir::Pass::High, 1200.0, 1));
    assert!((f.damping[0] - 0.5).abs() < 0.01, "{:?}", f.damping);
}

#[test]
fn end_minus_one_is_a_region_that_plays_nothing() {
    let dir = scratch("silent_end");
    wav(&dir.join("a.wav"), 10).expect("wav");
    let inst = parse("<region> sample=a.wav end=-1\n", &dir);
    let zone = &inst.groups[0].zones[0];
    assert_eq!(zone.end, 0);
    assert_eq!(zone.start, 0);
}

#[test]
fn offset_end_and_loop_use_the_sample_frames() {
    let dir = scratch("frames");
    wav(&dir.join("a.wav"), 1000).expect("wav");
    let text = "<region> sample=a.wav offset=10 end=99 loop_mode=loop_continuous loop_start=20 loop_end=49\n";
    let inst = parse(text, &dir);
    let zone = inst
        .groups
        .first()
        .and_then(|g| g.zones.first())
        .expect("zone");
    assert_eq!((zone.start, zone.end), (10, 100), "SFZ end is inclusive");
    assert_eq!(
        zone.loops,
        vec![Loop {
            start: 20,
            end: 50,
            ..Loop::default()
        }]
    );
}

#[test]
fn loop_sustain_loops_until_release() {
    let dir = scratch("sustain");
    wav(&dir.join("a.wav"), 1000).expect("wav");
    let text = "<region> sample=a.wav loop_mode=loop_sustain loop_start=20 loop_end=49\n";
    let inst = parse(text, &dir);
    let zone = inst
        .groups
        .first()
        .and_then(|g| g.zones.first())
        .expect("zone");
    assert_eq!(
        zone.loops,
        vec![Loop {
            start: 20,
            end: 50,
            until_release: true,
            ..Loop::default()
        }]
    );
}

#[test]
fn unknown_opcodes_are_collected_not_fatal() {
    let dir = scratch("unknown");
    wav(&dir.join("a.wav"), 10).expect("wav");
    let inst = parse("<region> sample=a.wav vendor_unknown_op=2\n", &dir);
    let unknown = inst
        .diagnostics
        .iter()
        .find(|d| d.feature == "opcode vendor_unknown_op");
    assert_eq!(unknown.map(|d| d.impact), Some(Impact::Audible));
    assert_eq!(
        inst.groups.first().map(|g| g.zones.len()),
        Some(1),
        "the zone still plays"
    );
}

#[test]
fn missing_sample_is_reported_and_kept() {
    let dir = scratch("missing");
    let inst = parse("<region> sample=gone.wav\n", &dir);
    let report = inst
        .diagnostics
        .iter()
        .find(|d| d.feature == "samples not found");
    assert_eq!(report.map(|d| d.impact), Some(Impact::Broken));
    assert_eq!(inst.samples.first().map(|s| s.frames), Some(0));
    assert_eq!(inst.groups.first().map(|g| g.zones.len()), Some(1));
}

#[test]
fn group_numbers_become_voice_groups_with_their_limits_and_off_modes() {
    let dir = scratch("voice_groups");
    wav(&dir.join("a.wav"), 1000).expect("wav");
    // An open hat (group 1, choked by 2, released when choked), a closed hat
    // (group 2, two voices, one per key, selfmask off, 50 ms off), and an
    // ungrouped region whose polyphony stays its own.
    let text = "\
<region> sample=a.wav key=46 group=1 off_by=2 off_mode=normal
<region> sample=a.wav key=42 group=2 polyphony=2 note_polyphony=1 note_selfmask=off off_time=0.05
<region> sample=a.wav key=60 polyphony=3
";
    let inst = parse(text, &dir);
    let [open, closed] = inst.voice_groups.as_slice() else {
        panic!("{:?}", inst.voice_groups)
    };
    assert!(open.release && open.voices == u16::MAX);
    assert_eq!(
        (closed.voices, closed.per_key, closed.quieter_only),
        (2, Some(1), false)
    );
    assert!(!closed.release && near(closed.fade_ms, 50.0));
    let groups: Vec<_> = (inst.groups.iter())
        .map(|g| (g.voice_group, g.off_by.first().copied(), g.polyphony))
        .collect();
    assert_eq!(
        groups,
        [
            (Some(0), Some(1), None),
            (Some(1), None, None),
            (None, None, Some(3))
        ]
    );
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
}

#[test]
fn builtin_oscillator_samples_translate_into_generators() {
    let dir = scratch("builtin_osc");
    let text = "\
<region> sample=*sine lokey=36 hikey=47
<region> sample=*saw lokey=48 hikey=59
<region> sample=*square lokey=60 hikey=71
<region> sample=*tri lokey=72 hikey=83
<region> sample=*noise lokey=84 hikey=95
<region> sample=*unknown_wave key=96
";
    let inst = parse(text, &dir);
    assert_eq!(inst.samples.len(), 0);
    assert_eq!(inst.groups.len(), 5);
    assert!(matches!(
        inst.groups[0].generator,
        Some(kontra_ir::Generator::Oscillator {
            wave: kontra_ir::Wave::Sine,
            ..
        })
    ));
    assert!(matches!(
        inst.groups[1].generator,
        Some(kontra_ir::Generator::Oscillator {
            wave: kontra_ir::Wave::Saw,
            ..
        })
    ));
    assert!(matches!(
        inst.groups[2].generator,
        Some(kontra_ir::Generator::Oscillator {
            wave: kontra_ir::Wave::Square { .. },
            ..
        })
    ));
    assert!(matches!(
        inst.groups[3].generator,
        Some(kontra_ir::Generator::Oscillator {
            wave: kontra_ir::Wave::Triangle,
            ..
        })
    ));
    assert!(matches!(
        inst.groups[4].generator,
        Some(kontra_ir::Generator::Oscillator {
            wave: kontra_ir::Wave::Random,
            ..
        })
    ));
    assert_eq!(inst.diagnostics.len(), 1);
    assert_eq!(inst.diagnostics[0].feature, "built-in sample");
    assert!(kontra_ir::validate(&inst).is_empty());
}

#[test]
fn probes_flac_and_aiff_samples_without_hound() {
    let dir = scratch("flac_aiff");
    flac(&dir.join("pad.flac"), 48_000).expect("flac");
    aiff(&dir.join("bell.aiff"), 22_050).expect("aiff");
    let text = "\
<region> sample=pad.flac key=c4
<region> sample=bell.aiff key=d4
";
    let inst = parse(text, &dir);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    assert_eq!(inst.samples.len(), 2);
    assert_eq!(
        (
            inst.samples[0].channels,
            inst.samples[0].rate,
            inst.samples[0].frames
        ),
        (2, 48_000, 48_000)
    );
    assert_eq!(
        (
            inst.samples[1].channels,
            inst.samples[1].rate,
            inst.samples[1].frames
        ),
        (2, 44_100, 22_050)
    );
}

#[test]
fn embedded_wav_smpl_loop_is_used_when_loop_mode_omits_points() {
    let dir = scratch("smpl_loop");
    wav_with_smpl(&dir.join("looped.wav"), 1_000, Some((120, 619))).expect("wav");
    let inst = parse("<region> sample=looped.wav loop_mode=loop_sustain\n", &dir);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    let zone = &inst.groups[0].zones[0];
    assert_eq!(
        zone.loops,
        vec![Loop {
            start: 120,
            end: 620,
            until_release: true,
            ..Loop::default()
        }]
    );
}

#[test]
fn large_region_group_dedup_is_linear_and_exact() {
    let dir = scratch("large_dedup");
    wav(&dir.join("a.wav"), 100).expect("wav");
    // 4,000 regions across 2,000 unique attack settings (each repeated twice).
    let mut text = String::with_capacity(200_000);
    for i in 0..4_000u32 {
        let bucket = i % 2_000;
        let key = (i % 128) as u8;
        text.push_str(&format!(
            "<region> sample=a.wav key={key} ampeg_attack={:.4}\n",
            f64::from(bucket) * 0.0005
        ));
    }
    let inst = parse(&text, &dir);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    assert_eq!(inst.samples.len(), 1);
    assert_eq!(inst.groups.len(), 2_000);
    assert_eq!(
        inst.groups.iter().map(|g| g.zones.len()).sum::<usize>(),
        4_000
    );
    assert!(inst.groups.iter().all(|g| g.zones.len() == 2));
}

#[test]
fn keyswitches_translate_ranges_default_and_labels() {
    let dir = scratch("keyswitches");
    wav(&dir.join("sus.wav"), 1000).expect("wav");
    wav(&dir.join("vib.wav"), 1000).expect("wav");
    wav(&dir.join("stac.wav"), 1000).expect("wav");
    // Mirrors VCSL keyswitch patches + note-name syntax + non-lowest sw_default.
    let text = "\
<global> sw_lokey=c3 sw_hikey=51 sw_default=c#3
<group> sw_last=48 sw_label=Sustain ampeg_release=0.3
<region> sample=sus.wav lokey=60 hikey=64
<region> sample=sus.wav lokey=65 hikey=72
<group> sw_last=c#3 sw_label=SusVib ampeg_release=0.3
<region> sample=vib.wav lokey=60 hikey=72
<group> sw_last=50 sw_label=Staccato ampeg_release=0.1
<region> sample=stac.wav lokey=60 hikey=72
";
    let inst = parse(text, &dir);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    assert!(ir::validate(&inst).is_empty());
    assert_eq!(inst.default_keyswitch, Some(49), "sw_default=c#3 -> 49");
    assert_eq!(
        inst.groups.len(),
        3,
        "distinct sw_last/sw_label must not merge"
    );

    let g0 = &inst.groups[0];
    let g1 = &inst.groups[1];
    let g2 = &inst.groups[2];
    assert_eq!(g0.name, "Sustain");
    assert_eq!(g0.zones.len(), 2, "regions sharing sw_last=48 deduplicate");
    assert_eq!(
        g0.start,
        vec![(ir::Join::And, StartRule::Keyswitch { range: 48..=48 })]
    );
    assert_eq!(g1.name, "SusVib");
    assert_eq!(
        g1.start,
        vec![(ir::Join::And, StartRule::Keyswitch { range: 49..=49 })]
    );
    assert_eq!(g2.name, "Staccato");
    assert_eq!(
        g2.start,
        vec![(ir::Join::And, StartRule::Keyswitch { range: 50..=50 })]
    );
}

#[test]
fn keyswitch_out_of_range_and_inverted_bounds_report_diagnostics() {
    let dir = scratch("keyswitches_bad");
    wav(&dir.join("a.wav"), 1000).expect("wav");
    let text = "\
<region> sample=a.wav sw_lokey=48 sw_hikey=50 sw_default=55 sw_last=52 key=60
<region> sample=a.wav sw_lokey=60 sw_hikey=48 sw_last=50 key=62
";
    let inst = parse(text, &dir);
    let features: Vec<&str> = inst
        .diagnostics
        .iter()
        .map(|d| d.feature.as_str())
        .collect();
    assert!(features.contains(&"keyswitch default"), "{features:?}");
    assert!(features.contains(&"keyswitch out of range"), "{features:?}");
    assert!(features.contains(&"keyswitch range"), "{features:?}");
    assert_eq!(inst.default_keyswitch, None);
}

#[test]
fn rt_decay_sets_release_decay_db_and_separates_groups() {
    let dir = scratch("rt_decay");
    wav(&dir.join("atk.wav"), 1000).expect("wav");
    wav(&dir.join("rel.wav"), 1000).expect("wav");
    let text = "\
<group> trigger=attack rt_decay=5
<region> sample=atk.wav key=60
<group> trigger=release rt_decay=3.5
<region> sample=rel.wav key=60
<group> trigger=release_key rt_decay=250
<region> sample=rel.wav key=62
<group> trigger=release rt_decay=-4
<region> sample=rel.wav key=64
";
    let inst = parse(text, &dir);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    assert!(ir::validate(&inst).is_empty());
    assert_eq!(inst.groups.len(), 4);

    // Non-release region ignores rt_decay.
    assert_eq!(inst.groups[0].trigger, ir::Trigger::Attack);
    assert!(near(inst.groups[0].release_decay_db, 0.0));

    // Release triggers preserve rt_decay clamped to 0..=200 dB/s.
    assert_eq!(inst.groups[1].trigger, ir::Trigger::Release);
    assert!(near(inst.groups[1].release_decay_db, 3.5));

    assert_eq!(inst.groups[2].trigger, ir::Trigger::Release);
    assert!(near(inst.groups[2].release_decay_db, 200.0));

    assert_eq!(inst.groups[3].trigger, ir::Trigger::Release);
    assert!(near(inst.groups[3].release_decay_db, 0.0));
}

#[test]
fn on_locc_and_on_hicc_translate_pedal_triggers_to_native_cc_relays() {
    let dir = scratch("on_cc");
    wav(&dir.join("note.wav"), 1000).expect("wav");
    wav(&dir.join("ped_on1.wav"), 1000).expect("wav");
    wav(&dir.join("ped_on2.wav"), 1000).expect("wav");
    wav(&dir.join("ped_off.wav"), 1000).expect("wav");
    let text = "\
<control> set_cc64=0
<group> trigger=attack
<region> sample=note.wav lokey=21 hikey=108
<group> lokey=127 hikey=0 on_locc64=65 on_hicc64=127 pitch_keytrack=0 amp_veltrack=0 seq_length=2
<region> sample=ped_on1.wav seq_position=1
<region> sample=ped_on2.wav seq_position=2
<group> key=-1 on_locc64=0 on_hicc64=64 pitch_keycenter=62 pitch_keytrack=0 amp_veltrack=0
<region> sample=ped_off.wav
";
    let inst = parse(text, &dir);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    assert!(ir::validate(&inst).is_empty());
    // 1 attack group + 2 pedal-on RR groups + 1 pedal-off group.
    assert_eq!(inst.groups.len(), 4);
    assert_eq!(inst.groups[0].zones[0].keys, 21..=108);
    assert_eq!(inst.groups[1].zones[0].keys, 60..=60);
    assert_eq!(inst.groups[2].zones[0].keys, 60..=60);
    assert_eq!(inst.groups[3].zones[0].keys, 62..=62);
    assert_eq!(inst.groups[3].zones[0].root, 62);

    assert!(
        inst.scripts.is_empty(),
        "on_locc/on_hicc must use native ir::RelayOn::Cc with zero KSP scripts"
    );
    assert!(inst.groups[0].relays.is_empty());
    assert_eq!(
        inst.groups[1].relays,
        vec![ir::Relay {
            on: ir::RelayOn::Cc {
                cc: 64,
                low: 65,
                high: 127,
                initial: Some(0),
                group: Some(1),
            },
            key: 60,
            velocity: Some(127),
            velocity_scale: None,
        }]
    );
    assert_eq!(
        inst.groups[2].relays,
        vec![ir::Relay {
            on: ir::RelayOn::Cc {
                cc: 64,
                low: 65,
                high: 127,
                initial: Some(0),
                group: Some(2),
            },
            key: 60,
            velocity: Some(127),
            velocity_scale: None,
        }]
    );
    assert_eq!(
        inst.groups[3].relays,
        vec![ir::Relay {
            on: ir::RelayOn::Cc {
                cc: 64,
                low: 0,
                high: 64,
                initial: Some(0),
                group: Some(3),
            },
            key: 62,
            velocity: Some(127),
            velocity_scale: None,
        }]
    );
    assert!(inst.groups[1].zones[0].one_shot);
    assert!(inst.groups[2].zones[0].one_shot);
    assert!(inst.groups[3].zones[0].one_shot);
}

#[test]
fn on_cc_edge_cases_unassigned_release_and_inverted() {
    let dir = scratch("on_cc_edges");
    wav(&dir.join("a.wav"), 1000).expect("wav");
    let text = "\
<region> sample=a.wav key=60 on_locc64=-1 on_hicc64=-1
<region> sample=a.wav key=62 trigger=release on_locc64=65 on_hicc64=127
<region> sample=a.wav key=64 on_locc1=100 on_hicc1=20
";
    let inst = parse(text, &dir);
    assert!(
        inst.scripts.is_empty(),
        "unassigned -1, release-disregarded, and inverted on_cc produce no script"
    );
    assert_eq!(inst.groups[0].zones[0].keys, 60..=60);
    assert_eq!(inst.groups[1].trigger, ir::Trigger::Release);
    let features: Vec<&str> = inst
        .diagnostics
        .iter()
        .map(|d| d.feature.as_str())
        .collect();
    assert_eq!(features, ["on_cc range"]);
}
