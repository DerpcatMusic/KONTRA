use super::*;

#[test]
fn a_multi_lfo_saw_uses_the_native_two_cycle_wave() {
    let doc = roxmltree::Document::parse(
        r#"<MultiLFO SawDepth="1" Freq="1" Retrigger="1" Bipolar="1"/>"#,
    )
    .unwrap();
    let (lfo, _) = modulation::shape(doc.root_element(), false).unwrap();
    let ir::Wave::Multi { weights, .. } = lfo.wave else {
        panic!("expected a mixed wave");
    };
    // The native [ref] returns 1, 0, 1 at phases 0, 1/4, 1/2.
    // In the neutral mixed wave the two-cycle saw is slot 1, inverted;
    // slot 5 is the one-cycle saw.
    assert_eq!(weights[1], -1.0);
    assert_eq!(weights[5], 0.0);
}

#[test]
fn a_mixed_lfo_uses_the_native_normalization_candidates() {
    let doc = roxmltree::Document::parse(
        r#"<MultiLFO SineDepth="1" TriangleDepth="0.5" SawDepth="0.5" NormalizeOutput="1" Freq="1" Retrigger="1"/>"#,
    )
    .unwrap();
    let (lfo, _) = modulation::shape(doc.root_element(), false).unwrap();
    let ir::Wave::Multi { weights, .. } = lfo.wave else {
        panic!("expected a mixed wave");
    };
    // Native [ref] returns unity; the dense-maximum approximation
    // incorrectly scales this setting to 0.8261.
    assert!((weights[0] + 1.0).abs() < 1e-6, "{}", weights[0]);

    let doc = roxmltree::Document::parse(
        r#"<MultiLFO SineDepth="0.7" TriangleDepth="0.3" SawDepth="0.4" SquareDepth="0.3" NoiseDepth="0.2" PulseWidth="0.4" NormalizeOutput="1" Freq="1" Retrigger="1"/>"#,
    )
    .unwrap();
    let (lfo, _) = modulation::shape(doc.root_element(), false).unwrap();
    let ir::Wave::Multi { weights, .. } = lfo.wave else {
        panic!("expected a mixed wave");
    };
    assert!((weights[0] + 0.7 * 0.807_960_9).abs() < 1e-6);
}

/// Every name is a sample of its own, 1000 frames long.
struct Stub;

impl Library for Stub {
    fn sample(&self, _: &str, reference: &str) -> Result<Sampled, String> {
        if reference.contains("missing") {
            return Err(format!("{reference}: not in this bank"));
        }
        // One whose file declares a forward loop over its second half.
        let loops = if reference.contains("looped") {
            vec![ir::Loop {
                start: 500,
                end: 1000,
                crossfade: 0,
                count: 0,
                alternating: false,
                until_release: false,
                tune_ratio: 1.0,
            }]
        } else {
            Vec::new()
        };
        let sample = ir::Sample {
            name: reference.into(),
            file: "bank.ufs".into(),
            offset: reference
                .bytes()
                .fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b))),
            len: None,
            channels: 1,
            frames: 1000,
            rate: 48_000,
            keystream: None,
            raw: None,
        };
        Ok(Sampled { sample, loops })
    }

    fn modules(&self) -> Vec<(String, Vec<u8>)> {
        Vec::new()
    }
}

#[test]
fn keygroups_become_groups_bundles_place_members_and_silent_layers_are_reported() {
    let xml = r#"<Program DisplayName="Synthetic" Gain="1" Polyphony="4">
      <Layers>
        <Layer Gain="1" Pan="0">
          <Keygroups>
            <Keygroup Gain="0.5" Pan="0" LowKey="60" HighKey="62" LowVelocity="1" HighVelocity="127">
              <Oscillators>
                <SamplePlayer Bypass="0" BaseNote="61" CoarseTune="1" SamplePath="./a.wav"/>
                <SamplePlayer Bypass="0" BaseNote="61" SamplePath="./missing.wav"/>
              </Oscillators>
            </Keygroup>
            <Keygroup Gain="1" Pan="0" LowKey="70" HighKey="70" LowVelocity="1" HighVelocity="127">
              <Inserts>
                <GainMatrix Bypass="0" Gain_1_1="1" Gain_1_2="0" Gain_2_1="0" Gain_2_2="1" Gain_3_1="0" Gain_3_2="0"/>
              </Inserts>
              <Oscillators>
                <SamplePlayer Bypass="0" BaseNote="70" SamplePath="./bundle/*l.wav*r.wav*c.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
        <Layer Gain="0" Pan="0">
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators>
                <SamplePlayer Bypass="0" BaseNote="60" SamplePath="./silent.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(out.name, "Synthetic");
    // 4 UVI voices, each a keygroup's zones: at most the bundle's three.
    assert_eq!(out.voices, 12);
    // One group per enabled keygroup; the silent layer's keygroup makes none.
    assert_eq!(out.groups.len(), 2);
    let first = &out.groups[0];
    assert!((first.volume_db - (-6.0206)).abs() < 1e-3);
    assert_eq!(first.zones.len(), 1);
    let zone = &first.zones[0];
    assert_eq!(
        (zone.keys.clone(), zone.root, zone.tune),
        (60..=62, 61, 1.0)
    );
    // Bundle: the matrix places L → left, R → right, the third member nowhere.
    let bundle = &out.groups[1];
    assert_eq!(bundle.zones.len(), 2);
    assert_eq!(bundle.zones[0].mix, vec![[1.0, 0.0]]);
    assert_eq!(bundle.zones[1].mix, vec![[0.0, 1.0]]);
    // a.wav, then the two placed bundle members; the unplaced and missing ones add none.
    assert_eq!(out.samples.len(), 3);
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.feature.starts_with("silent layer"))
    );
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.feature == "missing sample")
    );
}

#[test]
fn a_layer_sounds_through_its_aux_chain() {
    let xml = r#"<Program Gain="1">
      <Layers>
        <Layer Name="L" Gain="0" Pan="0">
          <BusRouters>
            <BusRouter Bypass="0" Gain="0.5" Destination="../../Aux0" PreFader="1"/>
          </BusRouters>
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="2" Pan="0" PreInsert="1">
          <Inserts>
            <DigitalEq Bypass="0"/>
            <Gain Bypass="0" Volume="0.5"/>
            <Convolver Bypass="0" Dry="0" Wet="1" SamplePath="./body.flac"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    // Main, the layer at its fader, the aux at its gain.
    assert_eq!(out.buses.len(), 3);
    assert_eq!(out.groups[0].bus, 1);
    assert!(out.groups[0].volume_db.abs() < 1e-3);
    let send = out.buses[1].sends[0];
    assert_eq!((send.bus, send.level, send.post_fader), (2, 0.5, false));
    let aux = &out.buses[2];
    assert!((aux.volume_db - 6.0206).abs() < 1e-3);
    // An EQ with no bands enabled is flat.
    assert_eq!(
        aux.inserts[0].as_ref().map(|e| &e.kind),
        Some(&ir::EffectKind::Eq([ir::Bell::FLAT; 4]))
    );
    assert!(
        matches!(aux.inserts[1].as_ref().map(|e| &e.kind), Some(&ir::EffectKind::Gain(g)) if g == 0.5)
    );
    assert!(matches!(
        aux.inserts[2].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Convolution { impulse: 0 })
    ));
    assert_eq!(out.impulses.len(), 1);
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.starts_with("silent layer"))
    );
}

#[test]
fn an_effect_rack_fans_out_to_its_chains_and_back() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="0.5" Pan="0">
        <Inserts>
          <EffectRack Bypass="0"><Chains>
            <AuxEffect Bypass="0" Gain="0.5" Pan="-1" DisplayName="Dry"/>
            <AuxEffect Bypass="0" Gain="0.25" Pan="0" DisplayName="Room">
              <Inserts><Gain Bypass="0" Volume="2"/></Inserts>
            </AuxEffect>
            <AuxEffect Bypass="1" Gain="1" DisplayName="Off"/>
          </Chains></EffectRack>
          <Gain Bypass="0" Volume="3"/>
        </Inserts>
        <Keygroups><Keygroup>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    // Main, the layer's entry, its three chains, the rack's wet and dry
    // buses, then the join.
    let b = &out.buses;
    assert_eq!(b.len(), 8);
    assert_eq!(out.groups[0].bus, 1);
    assert!(b[1].sends.iter().map(|s| s.bus).eq([2, 3, 4, 6]));
    // Not bypassed: the wet bus open, the dry one shut, both into the join.
    assert!(b[5].volume_db == 0.0 && b[6].volume_db < -100.0);
    assert!((5..=6).all(|n| b[n].sends[0].bus == 7));
    assert!(!b[1].to_main && !b[2].to_main);
    // A chain's gain is its fader into the join; a bypassed one is silent.
    let fader = |n: usize| b[n].volume_db;
    assert!((fader(2) + 6.0206).abs() < 1e-3 && (fader(3) + 12.0412).abs() < 1e-3);
    assert!(fader(4) < -100.0);
    assert!((2..=4).all(|n| b[n].sends[0].bus == 5 && b[n].sends[0].post_fader));
    // The panned chain ends on a balance; the other runs its own Gain.
    assert!(
        matches!(b[2].inserts[0].as_ref().map(|e| &e.kind), Some(&ir::EffectKind::Stereo { pan, .. }) if pan == -1.0)
    );
    assert!(
        matches!(b[3].inserts[0].as_ref().map(|e| &e.kind), Some(&ir::EffectKind::Gain(g)) if g == 2.0)
    );
    // The rest of the inserts and the layer's fader are on the join.
    assert!(
        matches!(b[7].inserts[0].as_ref().map(|e| &e.kind), Some(&ir::EffectKind::Gain(g)) if g == 3.0)
    );
    assert!(b[7].to_main && (b[7].volume_db + 6.0206).abs() < 1e-3);
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.starts_with("insert"))
    );
}

#[test]
fn a_keygroup_one_pole_and_its_velocity_route_reach_the_group() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Inserts>
            <DigitalEq Bypass="0"/>
            <OnePole Name="InsertFX1" Bypass="0" Freq="20000" KeyTracking="0" Mode="0">
              <Connections>
                <SignalConnection Ratio="-0.6" Source="@VoiceParam Velocity" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="0" Inverted="1"/>
                <SignalConnection Ratio="-0.6" Source="@MIDI CC 1" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="1" Inverted="1"/>
              </Connections>
            </OnePole>
          </Inserts>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert!(matches!(
        g.inserts[0].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Eq(_))
    ));
    let Some(ir::EffectKind::Filter(f)) = g.inserts[1].as_ref().map(|e| e.kind.clone()) else {
        panic!("{:?}", g.inserts);
    };
    // Inverted: 20 kHz × 1000^(−0.6(1 − v)), so 20 kHz × 1000^−0.6 at
    // velocity 0, rising 0.6 of the range's 9.97 octaves to 20 kHz at 1.
    assert_eq!(f.pass, ir::Pass::Low);
    assert_eq!(f.ladder, Some(ir::Ladder::OnePole));
    assert_eq!(f.hz, 20_000.0);
    assert!((f.octaves - 1000f32.log2()).abs() < 1e-4);
    assert_eq!(g.shapers[0].source, ir::Source::Velocity);
    assert_eq!(g.shapers[0].apply(1.0 / 127.0), 1.0);
    assert_eq!(g.shapers[0].apply(64.0 / 127.0), 0.5);
    assert_eq!(g.shapers[0].apply(1.0), 0.0);
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [ir::ModRoute::new(
            ir::Source::Shaped(0),
            ir::ParamAddr::FilterCutoff { insert: 1 },
            -0.6
        )]
    );
    assert!(g.mods[0].name.starts_with('#'), "{:?}", g.mods[0].name);
    let features: Vec<_> = out.diagnostics.iter().map(|d| d.feature.as_str()).collect();
    assert!(!features.contains(&"insert DigitalEq"), "{features:?}");
    assert!(
        !features
            .iter()
            .any(|f| f.contains("OnePole") || f.contains("Freq")),
        "{features:?}"
    );
}

#[test]
fn a_filters_envelope_and_lfo_routes_are_named_and_a_bypassed_one_waits_for_its_script() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" DelayTime="0" RiseTime="0" Freq="2" Depth="1" Phase="0" WaveFormType="0" Retrigger="1" Bipolar="1"/>
      </Modulators>
      <Scripts><ScriptProcessor Name="EventProcessor0" Bypass="0" API_version="21"><script><![CDATA[--]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Modulators>
          <DAHDSR Name="DAHDSR 2" Bypass="0" DelayTime="0.1" AttackTime="0.2" AttackCurve="0" HoldTime="0" DecayTime="0.5" DecayCurve="-0.5" SustainLevel="0.25" ReleaseTime="1" ReleaseCurve="0" VelocityAmount="0" VelocitySens="0"/>
        </Modulators>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Inserts>
            <XpanderFilter Name="InsertFX0" Bypass="0" Freq="500" Q="0" KeyTracking="0" Mode="3" DistortionType="0" Drive="0" Fat="1" Algorithm="0" Oversampling="0">
              <Connections>
                <SignalConnection Ratio="0.5" Source="@MIDI CC 1" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="1" Inverted="0"/>
                <SignalConnection Ratio="0.3" Source="$Program/LFO 1" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                <SignalConnection Ratio="1" Source="$Layer/DAHDSR 2" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </XpanderFilter>
          </Inserts>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let cutoffs: Vec<_> = g
        .mods
        .iter()
        .filter_map(|m| match m.route {
            ir::ModRoute {
                target: ir::ParamAddr::FilterCutoff { .. },
                source,
                depth,
                law: ir::RouteLaw::Linear,
                ..
            } => Some((source, depth, m.name.starts_with('#'))),
            _ => None,
        })
        .collect();
    // The bypassed controller waits at 0 for a script to turn it on.
    assert_eq!(
        cutoffs,
        [
            (ir::Source::Controller(1), 0.0, true),
            (ir::Source::Lfo(0), 0.3, true),
            (ir::Source::Envelope(0), 1.0, true),
        ]
    );
    let e = &g.envelopes[0];
    assert_eq!(e.sustain, Some(3));
    assert_eq!(
        e.points.iter().map(|p| (p.ms, p.level)).collect::<Vec<_>>(),
        [
            (100.0, 0.0),
            (200.0, 1.0),
            (0.0, 1.0),
            (500.0, 0.25),
            (1000.0, 0.0)
        ]
    );
    let features: Vec<_> = out.diagnostics.iter().map(|d| d.feature.as_str()).collect();
    assert!(!features.iter().any(|f| f.contains("Freq")), "{features:?}");
}

#[test]
fn a_keygroup_xpander_is_the_explicit_ladder_with_its_taps_q_and_drive() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Inserts>
            <XpanderFilter Name="InsertFX0" Bypass="0" Freq="1008.4754" Q="0.2" KeyTracking="0" Mode="9" DistortionType="0" Drive="-20" Fat="0" Algorithm="0" Oversampling="0">
              <Connections>
                <SignalConnection Ratio="0.5" Source="@MIDI CC 1" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                <SignalConnection Ratio="1.5" Source="@MIDI CC 1" Destination="Q" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </XpanderFilter>
            <XpanderFilter Name="InsertFX1" Bypass="0" Freq="500" Q="0" KeyTracking="0" Mode="3" DistortionType="0" Drive="0" Fat="1" Algorithm="1" Oversampling="0"/>
          </Inserts>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let Some(ir::EffectKind::Filter(f)) = g.inserts[0].as_ref().map(|e| e.kind.clone()) else {
        panic!("{:?}", g.inserts);
    };
    // Mode 9 is the four-pole band; Q 0.2 is the resonance, so k = 2(1 − 0.2).
    assert_eq!(f.ladder, Some(ir::Ladder::Explicit { taps: 10, fat: 0.0 }));
    assert!((f.hz - 1008.4754).abs() < 1e-3);
    assert!((f.damping[0] - 1.6).abs() < 1e-6);
    assert!((f.gain - 0.1).abs() < 1e-6);
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [
            ir::ModRoute::new(
                ir::Source::Controller(1),
                ir::ParamAddr::FilterCutoff { insert: 0 },
                0.5
            ),
            // Q scales the resonance by the connection law, its ratio clamped.
            ir::ModRoute::new(
                ir::Source::Controller(1),
                ir::ParamAddr::FilterResonance { insert: 0 },
                1.0
            )
        ]
    );
    // Algorithm II is the zero-delay ladder, with nothing left unsaid.
    let Some(ir::EffectKind::Filter(z)) = g.inserts[1].as_ref().map(|e| e.kind.clone()) else {
        panic!("{:?}", g.inserts);
    };
    assert_eq!(z.ladder, Some(ir::Ladder::ZeroDelay(4)));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn a_keygroup_ms20_is_the_sallen_key_with_its_morph_q_and_trimmed_curve() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Inserts>
            <MS20 Name="InsertFX2" Bypass="0" Freq="500" Q="0.4" KeyTracking="0" ResonanceTrim="0.55" ReferenceVoltage="2" Morph="0.25">
              <Connections>
                <SignalConnection Ratio="-0.5" Source="@MIDI CC 1" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </MS20>
          </Inserts>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let Some(ir::EffectKind::Filter(f)) = g.inserts[0].as_ref().map(|e| e.kind.clone()) else {
        panic!("{:?}", g.inserts);
    };
    let Some(ir::Ladder::SallenKey { morph, curve }) = f.ladder else {
        panic!("{:?}", f.ladder);
    };
    // Trim 0.55 sits halfway between the sixth and seventh pairs.
    assert!((morph - 0.25).abs() < 1e-6);
    assert!((curve[0] - 2.067_022).abs() < 1e-5 && (curve[1] - 1.808_917).abs() < 1e-5);
    assert!((f.damping[0] - 1.2).abs() < 1e-6 && (f.gain - 2.0).abs() < 1e-6);
    assert_eq!(g.mods.len(), 1);
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn an_oscillators_bend_and_controller_pitch_routes_reach_its_group() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="1" DelayTime="0" RiseTime="0" Freq="0.5" Depth="0.5" Phase="0.25" WaveFormType="0" Retrigger="0" Bipolar="1"/>
        <MultiLFO Name="Multi LFO 1" Bypass="0" SyncToHost="0" SineDepth="1" TriangleDepth="0.5" SawDepth="0" SquareDepth="0" NoiseDepth="0" RiseTime="0" Freq="1" Depth="1" Retrigger="1" Bipolar="1" Invert="0" NormalizeOutput="1"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators>
            <SamplePlayer Bypass="0" SamplePath="./a.wav">
              <Connections>
                <SignalConnection Ratio="2" Source="@PitchBend" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                <SignalConnection Ratio="1" Source="@PitchBend" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="1"/>
                <SignalConnection Ratio="0.5" Source="@MIDI CC 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                <SignalConnection Ratio="0" Source="@MIDI CC 2" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                <SignalConnection Ratio="12" Source="@PitchBend" Destination="Pitch" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
                <SignalConnection Ratio="0.6" Source="$Program/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="1"/>
                <SignalConnection Ratio="0.7" Source="$Program/Multi LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </SamplePlayer>
          </Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let pitch =
        |source, semitones| ir::ModRoute::new(source, ir::ParamAddr::Pitch, 1.0).span(semitones);
    assert_eq!(
        out.groups[0]
            .mods
            .iter()
            .map(|m| m.route)
            .collect::<Vec<_>>(),
        [
            pitch(ir::Source::PitchBend, 2.0),
            pitch(ir::Source::PitchBend, -1.0),
            pitch(ir::Source::Controller(1), 0.5),
            // Inverted, at half depth.
            pitch(ir::Source::Lfo(0), -0.3),
            pitch(ir::Source::Lfo(1), 0.7),
        ]
    );
    assert_eq!(
        out.groups[0].lfos[0],
        ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Beats(0.5),
            phase: 0.25,
            fade_ms: 0.0,
            clock: ir::Clock::Free,
        }
    );
    // Sine and half a triangle, normalized by their peak, 1.0511.
    let ir::Wave::Multi {
        weights,
        normalize: false,
        ..
    } = out.groups[0].lfos[1].wave
    else {
        panic!("{:?}", out.groups[0].lfos[1]);
    };
    let k = 1.0 / 1.051_102;
    let expected = [-k, 0.0, -0.5 * k, 0.0, 0.0, 0.0];
    assert!(
        weights
            .iter()
            .zip(expected)
            .all(|(w, e)| (w - e).abs() < 1e-4),
        "{weights:?}"
    );
    // Only the mapped connection is left to report.
    let pitch_notes: Vec<_> = out
        .diagnostics
        .iter()
        .filter(|d| d.feature == "modulation Pitch")
        .map(|d| d.detail.as_str())
        .collect();
    assert_eq!(
        pitch_notes,
        // The mapped bend, its mapper missing.
        ["1× (first: @PitchBend)"],
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_held_macro_on_a_bends_ratio_sets_its_range() {
    // VWinds: 12 semitones scaled by "Pitch bend amount" (Macro 3 = 1/12);
    // a controller on the ratio is live, and stays reported.
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <ConstantModulation Name="Macro 3" Bypass="0" Bipolar="0" Value="0.083333336"/>
      </ControlSignalSources>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators>
            <SamplePlayer Bypass="0" SamplePath="./a.wav">
              <Connections>
                <SignalConnection Ratio="12" Source="@PitchBend" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0">
                  <Connections>
                    <SignalConnection Ratio="1" Source="$Program/Macro 3" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                  </Connections>
                </SignalConnection>
                <SignalConnection Ratio="2" Source="@PitchBend" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0">
                  <Connections>
                    <SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                  </Connections>
                </SignalConnection>
              </Connections>
            </SamplePlayer>
          </Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let kinds: Vec<_> = out.groups[0].mods.iter().map(|m| m.route).collect();
    let [
        ir::ModRoute {
            target: ir::ParamAddr::Pitch,
            source: ir::Source::PitchBend,
            span: semitones,
            ..
        },
    ] = kinds[..]
    else {
        panic!("{kinds:?}");
    };
    assert!((semitones - 1.0).abs() < 1e-6, "{semitones}");
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.feature == "modulation Pitch"),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_layer_ahd_bends_its_oscillators_pitch_through_breakpoints() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0">
        <Modulators>
          <AHD Name="AHD 1" Bypass="0" AttackTime="0" AttackCurve="0" HoldTime="0" DecayTime="0.03" DecayCurve="-0.5" VelocityAmount="0" Retrigger="1"/>
        </Modulators>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators>
            <SamplePlayer Bypass="0" SamplePath="./a.wav">
              <Connections>
                <SignalConnection Ratio="-2" Source="$Layer/AHD 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </SamplePlayer>
          </Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Pitch, 1.0).span(-2.0)]
    );
    let e = &g.envelopes[0];
    let (ms, levels): (Vec<_>, Vec<_>) = e.points.iter().map(|p| (p.ms, p.level)).unzip();
    assert_eq!(
        (e.start, ms, levels, e.sustain),
        (0.0, vec![0.0, 0.0, 30.0], vec![1.0, 1.0, 0.0], None)
    );
    // c = −0.5 passes (1 − c)/2 = 3/4 of its fall at half time.
    let k = e.points[2].curve;
    assert!(((0.5 * k).exp_m1() / k.exp_m1() - 0.75).abs() < 1e-5, "{k}");
    assert!(
        !out.diagnostics.iter().any(|d| d.feature.contains("Pitch")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_step_envelope_bends_pitch_through_a_held_step_table() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <StepEnvelope Name="Step Envelope 1" Bypass="0" SyncToHost="1" NumSteps="4" Freq="0.25" Retrigger="0" Bipolar="0" InterpolationMode="0" Smooth="0" Levels="0,000000 1,000000 0,500000 0,250000"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127">
        <Oscillators>
          <SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="12" Source="$Program/Step Envelope 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer>
        </Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Pitch, 1.0).span(12.0)]
    );
    // Four sixteenths a cycle, on the song clock.
    assert_eq!(
        (g.lfos[0].wave, g.lfos[0].rate, g.lfos[0].clock),
        (ir::Wave::Saw, ir::Rate::Beats(1.0), ir::Clock::Free)
    );
    let shaper = &g.shapers[0];
    assert_eq!(shaper.source, ir::Source::Lfo(0));
    // The saw reads 1 − 2p, entering the table at 1 − p: each step's middle.
    for (p, level) in [(0.125, 0.0), (0.375, 1.0), (0.625, 0.5), (0.875, 0.25)] {
        let x = 1.0 - 2.0 * p;
        assert!((shaper.apply((x + 1.0) / 2.0) - level).abs() < 1e-6, "{p}");
    }
}

#[test]
fn a_macro_holds_its_crossfade_cells_where_its_mappers_put_them() {
    // Bipolar Macro 1 at 0 reads its mappers at their start, as a unipolar
    // one: variant a's bell is 1 there, b's is 0 (dropped); c rides at half
    // ratio.
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <ConstantModulation Name="Macro 1" Bipolar="1" Value="0"/>
      </ControlSignalSources>
      <Mappers>
        <ControlSignalMapper Name="Mapper 0" Min="0" Max="1">1,0 0,0 0,0</ControlSignalMapper>
        <ControlSignalMapper Name="Mapper 1" Min="0" Max="1">0,0 0,4 0,6 0,0</ControlSignalMapper>
      </Mappers>
      <Layers>
        <Layer Gain="1" Pan="0">
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Inserts>
                <GainMatrix Bypass="0" Gain_1_1="1" Gain_2_2="1" Gain_3_1="1">
                  <Connections>
                    <SignalConnection Ratio="1" Source="$Program/Macro 1" Destination="Gain_1_1" Mapper="Mapper 0"/>
                    <SignalConnection Ratio="1" Source="$Program/Macro 1" Destination="Gain_2_2" Mapper="Mapper 1"/>
                    <SignalConnection Ratio="0.5" Source="$Program/Macro 1" Destination="Gain_3_1" Mapper="Mapper 1"/>
                  </Connections>
                </GainMatrix>
              </Inserts>
              <Oscillators>
                <SamplePlayer Bypass="0" SamplePath="./v/*a.wav*b.wav*c.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let mixes: Vec<_> = out.groups[0].zones.iter().map(|z| z.mix.clone()).collect();
    // a at 1; b is silent and not loaded; c at 1 - 0.5 + 0.5 * 0.
    assert_eq!(mixes, vec![vec![[1.0, 0.0]], vec![[0.5, 0.0]]]);
    assert_eq!(out.samples.len(), 2);
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.starts_with("matrix cell"))
    );
}

/// VWinds' release: the script ramps its Release modulation to 1, which
/// takes the bipolar brightness macro (CC 102 at ratio 1 − mapper·release)
/// back to its Value 0, where the lowest bell is silent, while the same
/// modulation drifts the pitch up (Clarinet A: 1.4 semitones). Read at
/// `(x + 1)/2` the macro rested halfway, on loud bells: the sustain rang on
/// over its release sample a semitone sharp.
#[test]
fn a_released_vwinds_sustain_falls_silent_as_its_pitch_drifts() {
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <ScriptEventModulation Name="Script Event Modulation 1" EventId="2" Bipolar="0"/>
        <ConstantModulation Name="Macro 1" Bipolar="1" Value="0">
          <Connections>
            <SignalConnection Ratio="1" Source="@MIDI CC 102" Destination="Value">
              <Connections>
                <SignalConnection Ratio="-1" Source="$Program/Script Event Modulation 1" Destination="Ratio"/>
              </Connections>
            </SignalConnection>
          </Connections>
        </ConstantModulation>
      </ControlSignalSources>
      <Mappers>
        <ControlSignalMapper Name="Mapper 0" Min="0" Max="1">0,0 1,0 0,0 0,0 0,0</ControlSignalMapper>
        <ControlSignalMapper Name="Mapper 1" Min="0" Max="1">0,0 0,0 1,0 1,0 0,0</ControlSignalMapper>
      </Mappers>
      <Layers>
        <Layer Gain="1" Pan="0">
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Inserts>
                <GainMatrix Bypass="0" Gain_1_1="1" Gain_2_2="1">
                  <Connections>
                    <SignalConnection Ratio="1" Source="$Program/Macro 1" Destination="Gain_1_1" Mapper="Mapper 0"/>
                    <SignalConnection Ratio="1" Source="$Program/Macro 1" Destination="Gain_2_2" Mapper="Mapper 1"/>
                  </Connections>
                </GainMatrix>
              </Inserts>
              <Oscillators>
                <SamplePlayer Bypass="0" SamplePath="./v/*a.wav*b.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let ir::Source::Blend(b) = g.shapers[0].source else {
        panic!("{:?}", g.shapers)
    };
    let blend = &g.blends[usize::from(b)];
    // The macro's position at a wind (CC 102) and a release ramp.
    let macro_at = |wind: f32, release: f32| {
        let term = &blend.terms[0];
        let factor = term.factors[0].at(term.factors[0].input.apply(release));
        blend.base + term.amount * term.input.apply(wind) * factor
    };
    let cells = |x: f32| -> Vec<f32> { g.shapers.iter().map(|s| s.apply(x)).collect() };
    // Played: the wind picks its bell; released, every bell is closed.
    assert_eq!(cells(macro_at(0.25, 0.0)), [1.0, 0.0]);
    assert_eq!(cells(macro_at(0.6, 0.0)), [0.0, 1.0]);
    assert_eq!(cells(macro_at(0.6, 1.0)), [0.0, 0.0]);
}

#[test]
fn a_macro_a_controller_moves_crossfades_its_cells_live() {
    // Macro 1 = 0 + CC 102 × 0.5 (bipolar, read as its value), its
    // ratio scaled by CC 104 through a mapper; the cell reads Mapper 0.
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <ConstantModulation Name="Macro 1" Bipolar="1" Value="0">
          <Connections>
            <SignalConnection Ratio="0.5" Source="@MIDI CC 102" Destination="Value">
              <Connections>
                <SignalConnection Ratio="1" Source="@MIDI CC 104" Destination="Ratio" Mapper="Mapper 1"/>
                <SignalConnection Ratio="1" Source="@MIDI CC 106" Destination="Ratio" Mapper="Mapper 0" Inverted="1"/>
                <SignalConnection Ratio="0.6" Source="@PitchBend" Destination="Ratio">
                  <Connections>
                    <SignalConnection Ratio="1" Source="$Program/Macro 6" Destination="Ratio"/>
                  </Connections>
                </SignalConnection>
                <SignalConnection Ratio="1" Source="$Program/Script Event Modulation 10" Destination="Ratio" Mapper="Mapper 2"/>
              </Connections>
            </SignalConnection>
          </Connections>
        </ConstantModulation>
        <ConstantModulation Name="Macro 6" Bipolar="0" Value="0.5"/>
        <ScriptEventModulation Name="Script Event Modulation 10" EventId="14" Bipolar="1"/>
      </ControlSignalSources>
      <Mappers>
        <ControlSignalMapper Name="Mapper 0" Min="0" Max="1">0,0 1,0</ControlSignalMapper>
        <ControlSignalMapper Name="Mapper 1" Min="0" Max="1">0,0 0,5 1,0</ControlSignalMapper>
        <ControlSignalMapper Name="Mapper 2" Min="0" Max="1">1,0 0,8 0,6 0,2</ControlSignalMapper>
      </Mappers>
      <Layers>
        <Layer Gain="1" Pan="0">
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Inserts>
                <GainMatrix Bypass="0" Gain_1_1="1" Gain_2_2="1">
                  <Connections>
                    <SignalConnection Ratio="1" Source="$Program/Macro 1" Destination="Gain_2_2" Mapper="Mapper 0"/>
                    <SignalConnection Ratio="1" Source="@MIDI CC 102" Destination="Gain_3_1"/>
                  </Connections>
                </GainMatrix>
                <GainMatrix Bypass="1" Gain_1_1="1">
                  <Connections>
                    <SignalConnection Ratio="1" Source="@MIDI CC 102" Destination="Gain_1_1"/>
                  </Connections>
                </GainMatrix>
              </Inserts>
              <Oscillators>
                <SamplePlayer Bypass="0" SamplePath="./v/*a.wav*b.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    // b keeps its saved cell; the route moves it.
    assert_eq!(g.zones[1].mix, vec![[0.0, 1.0]]);
    let route = g.mods.iter().find_map(|m| match m.route {
        ir::ModRoute {
            target: ir::ParamAddr::ZoneMix { zone, row, side },
            source,
            ..
        } => Some((source, zone, row, side)),
        _ => None,
    });
    assert_eq!(route, Some((ir::Source::Shaped(0), 1, 0, 1)));
    assert_eq!(g.shapers[0].source, ir::Source::Blend(0));
    assert_eq!(g.shapers[0].table, vec![0.0, 1.0]);
    let blend = &g.blends[0];
    assert_eq!(blend.base, 0.0);
    let term = &blend.terms[0];
    assert_eq!(term.input.source, ir::Source::Controller(102));
    assert_eq!(term.amount, 0.5);
    assert_eq!(term.factors[0].input.source, ir::Source::Controller(104));
    assert_eq!(term.factors[0].input.table, vec![0.0, 0.5, 1.0]);
    // An inverted controller reads its mapper at `1 − x`.
    assert_eq!(term.factors[1].input.source, ir::Source::Controller(106));
    assert_eq!(term.factors[1].input.table, vec![1.0, 0.0]);
    // Macro 6 holds the bend's ratio at half: 0.6 × 0.5.
    assert_eq!(term.factors[2].input.source, ir::Source::PitchBend);
    assert!((term.factors[2].depth - 0.3).abs() < 1e-6);
    // A bipolar script modulation reads its mapper at `(x + 1)/2`.
    assert_eq!(term.factors[3].input.source, ir::Source::Script(14));
    let half = [0.7, 0.6, 0.4, 0.2];
    for (got, want) in term.factors[3].input.table.iter().zip(half) {
        assert!(
            (got - want).abs() < 1e-5,
            "{:?}",
            term.factors[3].input.table
        );
    }
    // A row past the two-channel bundle and a bypassed matrix move nothing.
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.starts_with("matrix") || d.feature.starts_with("modulation")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn an_aux_eqs_gain_scale_connections_move_its_bands_live() {
    let xml = r#"<Program Gain="1">
      <Modulations>
        <ScriptEventModulation Name="Script Event Modulation 8" EventId="8" Bipolar="0"/>
        <ConstantModulation Name="Macro 6" Bipolar="0" Value="0.5"/>
      </Modulations>
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <DigitalEq Bypass="0" GainScale="0"
              Enabled1="1" Type1="6" Slope1="0" Freq1="261.6" Gain1="-6" Bandwidth1="0.4"
              Enabled2="0" Type2="6" Gain2="-9"
              Enabled3="1" Type3="5" Slope3="1" Freq3="3139.5" Gain3="-6.5">
              <Mappers>
                <ControlSignalMapper Name="Mapper 51" Min="-1" Max="1">-1,0 0,0 1,0</ControlSignalMapper>
              </Mappers>
              <Connections>
                <SignalConnection Ratio="1" Source="$Program/Script Event Modulation 8" Destination="GainScale" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                <SignalConnection Ratio="0.3" Source="@PitchBend" Destination="GainScale" Mapper="Mapper 51" ConnectionMode="0" Bypass="0" Inverted="0">
                  <Connections>
                    <SignalConnection Ratio="1" Source="$Program/Macro 6" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                  </Connections>
                </SignalConnection>
              </Connections>
            </DigitalEq>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let aux = out.buses.last().unwrap();
    let Some(ir::EffectKind::Eq(bells)) = aux.inserts[0].as_ref().map(|e| e.kind.clone()) else {
        panic!("{:?}", aux.inserts);
    };
    // GainScale 0: flat at rest, the enabled bands in order.
    assert_eq!(
        (bells[0].shape, bells[1].shape),
        (ir::Shape::Peak, ir::Shape::HighShelf)
    );
    assert!(bells.iter().all(|b| b.gain_db == 0.0));
    // A 0.4-octave peak: Q 1/(2^0.2 − 2^−0.2).
    assert!((bells[0].q - 3.596).abs() < 1e-2, "{}", bells[0].q);
    // One blend of both connections moves each band by its own gain.
    let depths: Vec<_> = aux
        .mods
        .iter()
        .map(|m| match *m {
            ir::ModRoute {
                target: ir::ParamAddr::EffectParam { insert: 0, param },
                source: ir::Source::Blend(0),
                depth,
                ..
            } => (param, depth),
            _ => panic!("{m:?}"),
        })
        .collect();
    use ir::EffectParam::BellGain;
    assert_eq!(depths, [(BellGain(0), -6.0), (BellGain(1), -6.5)]);
    let terms = &aux.blends[0].terms;
    assert_eq!(terms[0].input.source, ir::Source::Script(8));
    // The macro at 0.5 halves the bend's ratio.
    assert_eq!(terms[1].input.source, ir::Source::PitchBend);
    assert!((terms[1].amount - 0.15).abs() < 1e-6);
    // GainScale adds the mapper's output as it is: a bipolar
    // mapper is not re-centred, so the bend rests at 0.
    assert_eq!(terms[1].input.table, [-1.0, 0.0, 1.0]);
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("GainScale"))
    );
}

#[test]
fn a_step_envelope_pans_its_keygroup() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <StepEnvelope Name="Step Envelope 1" Bypass="0" SyncToHost="1" NumSteps="2" Freq="0.5" Retrigger="1" Bipolar="1" InterpolationMode="0" Smooth="0" Levels="-1,000000 1,000000"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127" Pan="0">
          <Connections>
            <SignalConnection Ratio="0.5" Source="$Program/Step Envelope 1" Destination="Pan" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [ir::ModRoute::new(
            ir::Source::Shaped(0),
            ir::ParamAddr::Pan,
            0.5
        )]
    );
    assert_eq!(
        (g.lfos[0].rate, g.lfos[0].clock),
        (ir::Rate::Beats(1.0), ir::Clock::Voice)
    );
    assert!(
        !out.diagnostics.iter().any(|d| d.feature.contains("Pan")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_mapped_bend_bends_pitch_through_its_mapper() {
    let xml = r#"<Program Gain="1">
      <Mappers><ControlSignalMapper Name="Mapper 1" Min="-1" Max="2" Integer="0" Discrete="0">-1,0 0,0 0,5 1,0</ControlSignalMapper></Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="2" Source="@PitchBend" Destination="Pitch" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Pitch, 1.0).span(2.0)]
    );
    assert_eq!(g.shapers[0].source, ir::Source::PitchBend);
    assert_eq!(g.shapers[0].table, vec![-1.0, 0.0, 1.0, 2.0]);
}

#[test]
fn a_mapped_script_modulation_bends_pitch_through_its_mapper() {
    let xml = r#"<Program Gain="1">
      <Modulators><ScriptEventModulation Name="Script Event Modulation 1" EventId="2" Bipolar="0"/></Modulators>
      <Mappers><ControlSignalMapper Name="Mapper 1" Min="0" Max="1" Integer="0" Discrete="0">0,0 0,25 1,0</ControlSignalMapper></Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="2" Source="$Program/Script Event Modulation 1" Destination="Pitch" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Pitch, 1.0).span(2.0)]
    );
    assert_eq!(g.shapers[0].source, ir::Source::Script(2));
    assert_eq!(g.shapers[0].table, vec![0.0, 0.25, 1.0]);
}

#[test]
fn an_aux_matrix_spreads_the_first_channel_to_both_sides() {
    // VWinds: keygroups sum into channel 1; the aux spreads it at 0.7.
    let xml = r#"<Program Gain="1">
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <GainMatrix Bypass="0" Gain_1_1="0.7" Gain_1_2="0.7" Gain_2_2="0" Gain_3_3="1"/>
            <TrackDelay Bypass="0" SyncToHost="0" DelayTime="0"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let aux = out.buses.last().unwrap();
    assert_eq!(
        aux.inserts[0].as_ref().map(|e| e.kind.clone()),
        Some(ir::EffectKind::Matrix([[0.7, 0.0], [0.7, 0.0]]))
    );
    assert!(matches!(
        aux.inserts[1].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Delay(d)) if d.time == ir::DelayTime::Ms(0.0)
    ));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn an_aux_eq_past_four_bands_runs_as_eqs_in_series() {
    let bands: String = (1..=6)
        .map(|n| format!(r#" Enabled{n}="1" Type{n}="6" Slope{n}="0" Freq{n}="{}" Gain{n}="{n}" Bandwidth{n}="0.1""#, n * 500))
        .collect();
    let xml = format!(
        r#"<Program Gain="1"><Auxs><AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1"><Inserts>
          <DigitalEq Bypass="0" GainScale="1"{bands}>
            <Connections>
              <SignalConnection Ratio="1" Source="@MIDI CC 107" Destination="GainScale" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </DigitalEq>
          <Gain Bypass="0" Volume="0.5"/>
        </Inserts></AuxEffect></Auxs></Program>"#
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let aux = out.buses.last().unwrap();
    let gains: Vec<f32> = aux.inserts[..2]
        .iter()
        .flat_map(|e| match e.as_ref().map(|e| &e.kind) {
            Some(ir::EffectKind::Eq(b)) => b.map(|b| b.gain_db),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(gains, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 0.0, 0.0]);
    assert!(matches!(
        aux.inserts[2].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Gain(_))
    ));
    // Band 5 is the second EQ's first.
    assert!(aux.mods.iter().any(|m| matches!(
        *m,
        ir::ModRoute { target: ir::ParamAddr::EffectParam { insert: 1, param: ir::EffectParam::BellGain(0) }, depth, .. } if depth == 5.0
    )));
    assert!(!out.diagnostics.iter().any(|d| d.feature.contains("fourth")));
}

#[test]
fn a_keygroup_fade_uses_the_saved_native_curve() {
    let xml = r#"<Program Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups>
      <Keygroup LowKey="40" HighKey="80" LowKeyFade="20" HighKeyFade="20" LowVelocity="1" HighVelocity="127" LowVelocityFade="20" FadeCurve="2">
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
      </Keygroup></Keygroups></Layer></Layers></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let group = &out.groups[0];
    assert_eq!(group.zones[0].key_fade, (0, 0));
    let transfer = group
        .shapers
        .iter()
        .find(|t| t.source == ir::Source::Key)
        .unwrap();
    for (key, native) in [
        (40, 0.0),
        (45, 0.382_683_46),
        (50, 0.707_106_77),
        (60, 1.0),
        (70, 0.707_106_77),
        (80, 0.0),
    ] {
        assert!((transfer.apply(key as f32 / 127.0) - native).abs() < 1e-6);
    }
    let velocity = group
        .shapers
        .iter()
        .find(|t| t.source == ir::Source::Velocity)
        .unwrap();
    for (v, native) in [(1, 0.0), (6, 0.382_683_46), (11, 0.707_106_77), (21, 1.0)] {
        assert!((velocity.apply(v as f32 / 127.0) - native).abs() < 1e-6);
    }
    let linear = xml.replace("FadeCurve=\"2\"", "FadeCurve=\"1\"");
    let doc = roxmltree::Document::parse(&linear).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let transfer = out.groups[0]
        .shapers
        .iter()
        .find(|t| t.source == ir::Source::Key)
        .unwrap();
    assert!((transfer.apply(45.0 / 127.0) - 0.146_446_62).abs() < 1e-6);
}

#[test]
fn a_velocity_gain_route_reads_the_native_midi_velocity_range() {
    let xml = r#"<Program Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups>
      <Keygroup LowKey="0" HighKey="127"><Connections>
        <SignalConnection Ratio="1" Source="@VoiceParam Velocity" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
      </Connections><Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators></Keygroup>
    </Keygroups></Layer></Layers></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let transfer = &out.groups[0].shapers[0];
    assert_eq!(transfer.source, ir::Source::Velocity);
    for (velocity, native) in [(1, 0.0), (64, 0.5), (100, 0.785_714_3), (127, 1.0)] {
        assert!((transfer.apply(velocity as f32 / 127.0) - native).abs() < 1e-6);
    }
}

#[test]
fn velocity_controllers_and_lfos_scale_a_keygroups_gain_by_the_signed_law() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" DelayTime="0" RiseTime="0" Freq="2" Depth="0.5" Phase="0" WaveFormType="0" Retrigger="1" Bipolar="1"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="0.75" Source="@VoiceParam Velocity" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="-0.4" Source="@MIDI CC 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="0.6" Source="$Program/LFO 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let volume = |source, intensity| {
        ir::ModRoute::new(source, ir::ParamAddr::Volume, intensity)
            .law(ir::RouteLaw::Gain(ir::Curve::Signed))
    };
    assert_eq!(
        g.mods.iter().map(|m| m.route).collect::<Vec<_>>(),
        [
            volume(ir::Source::Shaped(0), 0.75),
            volume(ir::Source::Controller(1), -0.4),
            volume(ir::Source::Shaped(1), 0.6),
        ]
    );
    // Depth 0.5 inside `(m + 1)/2`: 0.25 at the trough, 0.75 at the crest.
    assert_eq!(g.shapers[1].table, [0.25, 0.75]);
    assert_eq!(g.shapers[1].source, ir::Source::Lfo(0));
    // −0.4 at CC 1 = 1: 1 − 0.4; 0.75 at velocity 0: 1 − 0.75.
    assert!((ir::Curve::Signed.gain(-0.4, 1.0) - 0.6).abs() < 1e-6);
    assert!((ir::Curve::Signed.gain(0.75, 0.0) - 0.25).abs() < 1e-6);
    assert!(out.diagnostics.iter().all(|d| !d.feature.contains("Gain")));
}

#[test]
fn an_amp_envelopes_curves_shape_its_stages() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <DAHDSR Name="DAHDSR 1" Bypass="0" DelayTime="0" AttackTime="0.1" AttackCurve="0.5" HoldTime="0" DecayTime="0" DecayCurve="-0.97" SustainLevel="1" ReleaseTime="5" ReleaseCurve="-0.97"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="$Program/DAHDSR 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let e = out.groups[0].envelope;
    let delayed = xml.replace(
        "DelayTime=\"0\" AttackTime=\"0.1\"",
        "DelayTime=\"0.1\" AttackTime=\"0\"",
    );
    let doc = roxmltree::Document::parse(&delayed).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let delayed = out.groups[0].envelope;
    assert_eq!(
        (delayed.delay, delayed.attack, delayed.lag),
        (0.1, 0.0, 0.0)
    );
    // Half way through a stage, (1 − c)/2 of it is done: 1/(1 + e^(k/2)).
    let half = |k: f32| 1.0 / (1.0 + (k / 2.0).exp());
    assert!((half(e.attack_shape) - 0.25).abs() < 1e-4, "{e:?}");
    assert!((half(e.decay_shape) - 0.985).abs() < 1e-4, "{e:?}");
    assert!((half(e.release_shape) - 0.985).abs() < 1e-4, "{e:?}");
    assert!(!out.diagnostics.iter().any(|d| d.feature.contains("curve")));

    // Distinct DecayCurve and ReleaseCurve are preserved independently with zero diagnostics.
    let split = xml.replace(
        "DecayTime=\"0\" DecayCurve=\"-0.97\" SustainLevel=\"1\"",
        "DecayTime=\"0.4\" DecayCurve=\"0.5\" SustainLevel=\"0.5\"",
    );
    let doc = roxmltree::Document::parse(&split).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let e = out.groups[0].envelope;
    assert!((half(e.decay_shape) - 0.25).abs() < 1e-4, "{e:?}");
    assert!((half(e.release_shape) - 0.985).abs() < 1e-4, "{e:?}");
    assert!(!out.diagnostics.iter().any(|d| d.feature.contains("curve")));
}

#[test]
fn a_delayed_rising_lfo_reaches_pitch_through_its_rise() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" WaveFormType="0" Freq="1.5" Depth="1" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0.5" RiseTime="1"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="0.5" Source="$Program/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert!(g.mods.iter().any(|m| m.route
        == ir::ModRoute::new(
            ir::Source::Envelope(0),
            ir::ParamAddr::RouteIntensity {
                of: ir::Source::Lfo(0)
            },
            1.0
        )));
    let levels: Vec<_> = g.envelopes[0]
        .points
        .iter()
        .map(|p| (p.ms, p.level))
        .collect();
    assert_eq!(levels, [(500.0, 0.0), (1000.0, 1.0)]);
    // 1.5 cycles a second, half a second late: three quarters back.
    assert!((g.lfos[0].phase - 0.25).abs() < 1e-6, "{:?}", g.lfos[0]);
    assert!(!out.diagnostics.iter().any(|d| d.feature.contains("Pitch")));
}

#[test]
fn a_controller_on_an_lfos_depth_scales_its_routes_by_the_connection_law() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" WaveFormType="0" Freq="5" Depth="1" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0" RiseTime="0">
          <Connections>
            <SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Depth" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="-0.5" Source="@VoiceParam Velocity" Destination="Depth" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="0.4" Source="$Program/LFO 2" Destination="Depth" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
        </LFO>
        <LFO Name="LFO 2" Bypass="0" SyncToHost="0" WaveFormType="0" Freq="0.5" Depth="0.5" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0" RiseTime="0"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="0.5" Source="$Program/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let scales: Vec<_> = g
        .mods
        .iter()
        .filter_map(|m| match m.route {
            ir::ModRoute {
                target: ir::ParamAddr::RouteIntensity { of },
                source,
                depth,
                ..
            } => Some((source, of, depth, m.name.starts_with('#'))),
            _ => None,
        })
        .collect();
    let of = ir::Source::Lfo(0);
    // The wheel: 1 − (1 − x) at ratio 1, named for the script's knob.
    assert!(
        scales.contains(&(ir::Source::Controller(1), of, 1.0, true)),
        "{scales:?}"
    );
    // Velocity at −0.5: 1 − 0.5·v, which is Intensity 0.5 on 1 − v.
    let falling = scales.iter().find(|s| s.2 == 0.5).expect("velocity scale");
    let ir::Source::Shaped(n) = falling.0 else {
        panic!("{falling:?}")
    };
    assert_eq!(g.shapers[usize::from(n)].source, ir::Source::Velocity);
    assert_eq!(g.shapers[usize::from(n)].apply(1.0 / 127.0), 1.0);
    assert_eq!(g.shapers[usize::from(n)].apply(64.0 / 127.0), 0.5);
    assert_eq!(g.shapers[usize::from(n)].apply(1.0), 0.0);
    // LFO 2 (depth 0.5) enters at (0.5·x + 1)/2.
    let wobble = scales
        .iter()
        .find(|s| (s.2 - 0.4).abs() < 1e-6)
        .expect("LFO scale");
    let ir::Source::Shaped(n) = wobble.0 else {
        panic!("{wobble:?}")
    };
    assert_eq!(g.shapers[usize::from(n)].table, [0.25, 0.75]);
    assert!(
        !out.diagnostics.iter().any(|d| d.feature.contains("Depth")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn an_lfo_on_an_lfos_freq_moves_its_rate_live() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" WaveFormType="0" Freq="12" Depth="1" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0" RiseTime="0">
          <Connections>
            <SignalConnection Ratio="1" Source="$Program/LFO 2" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
        </LFO>
        <LFO Name="LFO 2" Bypass="0" SyncToHost="0" WaveFormType="6" Freq="20" Depth="0.14" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0" RiseTime="0"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="0.5" Source="$Program/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let rates: Vec<_> = g
        .mods
        .iter()
        .filter_map(|m| match m.route {
            ir::ModRoute {
                target:
                    ir::ParamAddr::LfoParam {
                        param: ir::LfoParam::Hz,
                        lfo,
                    },
                source,
                depth,
                law: ir::RouteLaw::Range(range_hz),
                ..
            } => Some((source, lfo, depth, range_hz)),
            _ => None,
        })
        .collect();
    // LFO 2 at depth 0.14 adds 0.14 × 20 Hz per unit to LFO 1's rate.
    let [(ir::Source::Lfo(wobble), 0, depth, [0.0, 20.0])] = rates[..] else {
        panic!("{rates:?}")
    };
    assert!((depth - 0.14).abs() < 1e-6);
    // Random S&H draws once a cycle: the random wave at half the Hz.
    let wobble = g.lfos[usize::from(wobble)];
    assert_eq!(
        (wobble.wave, wobble.rate),
        (ir::Wave::Random, ir::Rate::Hz(10.0))
    );
    assert!(
        !out.diagnostics.iter().any(|d| d.feature.contains("Freq")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_macro_a_script_can_set_is_read_live_on_a_ratio_too() {
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <ConstantModulation Name="Macro 6" Bypass="0" Bipolar="0" Value="0.5"/>
        <ConstantModulation Name="Macro 7" Bypass="0" Bipolar="0" Value="0"/>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" WaveFormType="9" Freq="5" Depth="1" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0" RiseTime="0">
          <Connections>
            <SignalConnection Ratio="1" Source="$Program/Macro 7" Destination="Depth" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <UserTable>0 1 0 -1</UserTable>
        </LFO>
      </ControlSignalSources>
      <Scripts><ScriptProcessor Name="EventProcessor0" Bypass="0" API_version="21"><script><![CDATA[--]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="0.5" Source="$Program/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              <SignalConnection Ratio="2" Source="@MIDI CC 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0">
                <Connections>
                  <SignalConnection Ratio="1" Source="$Program/Macro 6" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                </Connections>
              </SignalConnection>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    // Macro 7 scales the (user table) LFO's depth live, Macro 6 the
    // wheel's pitch range (2 semitones at full) live: each a factor.
    let factor_of = |input: ir::Source| {
        let b = g.blends.iter().find(|b| b.terms[0].input.source == input)?;
        let [f] = &b.terms[0].factors[..] else {
            return None;
        };
        Some(f.input.source)
    };
    let Some(wheel_range @ ir::Source::Macro(_)) = factor_of(ir::Source::Controller(1)) else {
        panic!("{:?}", g.blends)
    };
    let lfo = g
        .blends
        .iter()
        .flat_map(|b| &b.terms)
        .flat_map(|t| &t.factors);
    let id = lfo.map(|f| f.input.source).find(|&s| s != wheel_range);
    let Some(id @ ir::Source::Macro(_)) = id else {
        panic!("{:?}", g.blends)
    };
    let id = id.script_channel().unwrap();
    // The tree the script sees names it.
    assert!(out.scripts[0].data.iter().any(|(name, text)| {
        name == "__program.lua" && String::from_utf8_lossy(text).contains(&format!("mod={id}"))
    }));
    let wheel = g.mods.iter().find_map(|m| match m.route {
        ir::ModRoute {
            target: ir::ParamAddr::Pitch,
            source: ir::Source::Blend(n),
            span: semitones,
            ..
        } if g.blends[usize::from(n)].terms[0].input.source == ir::Source::Controller(1) => {
            Some(semitones)
        }
        _ => None,
    });
    assert_eq!(wheel, Some(2.0));
}

#[test]
fn chaos_lfos_are_their_attractors() {
    for (wave, lorenz) in [("7", true), ("8", false)] {
        let node = format!(
            r#"<LFO Name="LFO 1" Bypass="0" SyncToHost="0" WaveFormType="{wave}" Freq="4.5" Depth="0.7" Phase="0" Retrigger="0" Bipolar="1" DelayTime="0" RiseTime="0"/>"#
        );
        let doc = roxmltree::Document::parse(&node).unwrap();
        let (lfo, depth) = modulation::lfo(doc.root_element()).expect("carried");
        let ir::Wave::Chaos { attractor, .. } = lfo.wave else {
            panic!("{lfo:?}")
        };
        assert_eq!(matches!(attractor, ir::Attractor::Lorenz { .. }), lorenz);
        assert_eq!(
            (lfo.rate, lfo.clock, depth),
            (ir::Rate::Hz(4.5), ir::Clock::Free, 0.7)
        );
    }
}

#[test]
fn a_wheel_on_a_send_scales_its_level_live() {
    // AO Crusader MW: CC 1 at ratio 1 on the send's Gain; the step
    // envelope (a note's) stays reported.
    let xml = r#"<Program Gain="1">
      <Modulators><StepModulator Name="Step Envelope 1" Bypass="0"/></Modulators>
      <Layers><Layer Gain="1" Pan="0">
        <BusRouters><BusRouter Bypass="0" Gain="0.5" Destination="../../Aux0" PreFader="0">
          <Connections>
            <SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="1" Source="$Program/Step Envelope 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
        </BusRouter></BusRouters>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
      <Auxs><AuxEffect Name="Aux0" Bypass="0" Gain="1" PreInsert="1"/></Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let layer = &out.buses[1];
    assert_eq!(layer.sends[0].level, 0.5);
    let [
        ir::ModRoute {
            source,
            target: ir::ParamAddr::BusSend { send: 0 },
            ..
        },
    ] = layer.mods[..]
    else {
        panic!("{:?}", layer.mods);
    };
    assert_eq!(source, ir::Source::Blend(0));
    let factor = &layer.blends[0].terms[0].factors[0];
    assert_eq!(
        (factor.input.source, factor.depth),
        (ir::Source::Controller(1), 1.0)
    );
    let gaps = out
        .diagnostics
        .iter()
        .filter(|d| d.feature == "modulation Gain");
    assert_eq!(
        gaps.map(|d| d.detail.as_str()).collect::<Vec<_>>(),
        ["1× (first: $Program/Step Envelope 1)"]
    );
}

#[test]
fn an_effect_on_an_aux_no_send_reaches_is_latent() {
    let program = |gain: &str| {
        format!(
            r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0">
        <BusRouters><BusRouter Bypass="0" Gain="{gain}" Destination="../../Aux3" PreFader="1"/></BusRouters>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
      <Auxs><AuxEffect Name="Aux3" Bypass="0" Gain="1" PreInsert="1">
        <Inserts><CrystalVerb Name="InsertFX0" Bypass="0" Rate="1"/></Inserts>
      </AuxEffect></Auxs>
    </Program>"#
        )
    };
    for (gain, impact) in [("0", ir::Impact::Latent), ("0.5", ir::Impact::Audible)] {
        let xml = program(gain);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
        let comb = out
            .diagnostics
            .iter()
            .find(|d| d.feature == "insert CrystalVerb");
        assert_eq!(
            comb.map(|d| d.impact),
            Some(impact),
            "{gain}: {:?}",
            out.diagnostics
        );
    }
}

#[test]
fn a_unipolar_lfo_scales_a_keygroups_gain_by_its_own_m() {
    // `m = (w + 1)·d/2` takes the plain law; inverted `1 − m`; a rising saw
    // is the rising ramp, read forward. Its depth routes are reported.
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" DelayTime="0" RiseTime="0" Freq="2" Depth="0.5" Phase="0" WaveFormType="0" Retrigger="1" Bipolar="0">
          <Connections>
            <SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Depth" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
        </LFO>
        <LFO Name="LFO 2" Bypass="0" SyncToHost="0" DelayTime="0" RiseTime="0" Freq="2" Depth="0.25" Phase="0" WaveFormType="3" Retrigger="1" Bipolar="0"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="-1" Source="$Program/LFO 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="0.5" Source="$Program/LFO 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="1"/>
            <SignalConnection Ratio="0.5" Source="$Program/LFO 2" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let tables: Vec<_> = g
        .shapers
        .iter()
        .map(|t| (t.source, t.table.clone()))
        .collect();
    assert_eq!(
        tables,
        [
            (ir::Source::Lfo(0), vec![0.0, 0.5]),
            (ir::Source::Lfo(0), vec![1.0, 0.5]),
            (ir::Source::Lfo(1), vec![0.0, 0.25]),
        ]
    );
    // At rest (wave −1) the first route leaves the gain alone: `1 + r·0`.
    assert!((ir::Curve::Signed.gain(-1.0, tables[0].1[0]) - 1.0).abs() < 1e-6);
    assert!(g.mods.iter().any(|m| matches!(
        m.route,
        ir::ModRoute {
            target: ir::ParamAddr::RouteIntensity { .. },
            ..
        }
    )));
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature == "unipolar LFO depth route")
    );
}

#[test]
fn a_rising_lfo_scales_a_keygroups_gain_through_its_rise() {
    // The rise scales the wave under the gain's table: `(1 + ρ·d·w)/2`.
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" DelayTime="0" RiseTime="0.5" Freq="2" Depth="0.5" Phase="0" WaveFormType="0" Retrigger="1" Bipolar="1"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="-1" Source="$Program/LFO 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert_eq!(g.shapers[0].source, ir::Source::Lfo(0));
    assert_eq!(g.shapers[0].table, [0.25, 0.75]);
    assert_eq!(
        g.envelopes[0].points.last().map(|p| (p.ms, p.level)),
        Some((500.0, 1.0))
    );
    let kinds: Vec<_> = g.mods.iter().map(|m| m.route).collect();
    assert!(kinds.contains(&ir::ModRoute::new(
        ir::Source::Envelope(0),
        ir::ParamAddr::RouteIntensity {
            of: ir::Source::Lfo(0)
        },
        1.0
    )));
    assert!(kinds.iter().any(|k| matches!(
        k,
        ir::ModRoute { target: ir::ParamAddr::Volume, source: ir::Source::Shaped(0), depth: intensity, .. } if *intensity == -1.0
    )));
}

#[test]
fn a_program_plays_in_a_part_that_cc_7_10_and_11_move() {
    let xml = r#"<Program Gain="1"><Layers/></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let c = out.output.controllers.unwrap();
    assert_eq!(
        (c.volume, c.pan, c.power, c.expression),
        (7, 10, 1, Some(11))
    );
    // Edition mode over the part's Gain, linear 0..10^(6/20).
    assert_eq!(c.top_db, 6.0);
    // A stereo pan turns the far side to `(1 + cos π·pan)/2`.
    assert_eq!(out.output.balance, ir::Balance::Cosine);
    // A mono sample's pan, at the default PanLaw 0: `(1 ∓ sin(π/2·pan))/2`.
    assert_eq!(out.output.mono, Some(ir::Balance::HalfSine));
}

#[test]
fn a_key_on_a_routes_ratio_scales_it_per_voice() {
    // VWinds' vibrato pitch: CC 103's route scaled by KeyFollow (bipolar,
    // read at `(k + 1)/2`) and here by Key at −0.5 (`1 − 0.5·x/127`).
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="3" Source="@MIDI CC 103" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0">
                <Connections>
                  <SignalConnection Ratio="1" Source="@VoiceParam KeyFollow" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                  <SignalConnection Ratio="-0.5" Source="@VoiceParam Key" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                </Connections>
              </SignalConnection>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert!(g.mods.iter().any(|m| matches!(m.route,
        ir::ModRoute { target: ir::ParamAddr::Pitch, source: ir::Source::Blend(0), span: semitones, .. } if semitones == 3.0
    )));
    let term = &g.blends[0].terms[0];
    assert_eq!(term.input.source, ir::Source::Controller(103));
    let [follow, key] = &term.factors[..] else {
        panic!("{:?}", term.factors)
    };
    assert_eq!(
        (follow.input.source, follow.depth, key.depth),
        (ir::Source::Key, 1.0, -0.5)
    );
    let t = &follow.input.table;
    assert_eq!(
        (t[0], t[30], t[60], t[120], t[127]),
        (0.0, 0.125, 0.5, 1.0, 1.0)
    );
    assert!((t[75] - (0.25f32.sqrt() + 1.0) / 2.0).abs() < 1e-6);
    assert_eq!((key.input.table[0], key.input.table[127]), (0.0, 1.0));
    // At key 60 the bend is 3 × 0.5 × (1 − 0.5·60/127).
    assert!((key.at(key.input.table[60]) - (1.0 - 0.5 * 60.0 / 127.0)).abs() < 1e-6);
    assert!(
        out.diagnostics.iter().all(|d| !d.feature.contains("Pitch")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_user_table_lfo_growls_on_every_player_through_its_table_and_depth() {
    // VWinds' growl: LFO 1 reads its 256-point table, a script modulation
    // scales its depth, and its routes sit on each player's Gain (ratio
    // scaled by Key) and Pitch alike.
    let points: Vec<String> = (0..256)
        .map(|j| format!("{:.6}", j as f32 / 256.0).replace('.', ","))
        .collect();
    let routes = r#"<Connections>
        <SignalConnection Name="a" Ratio="0.5" Source="$Program/LFO 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0">
          <Connections><SignalConnection Ratio="-1" Source="@VoiceParam Key" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
        </SignalConnection>
        <SignalConnection Name="b" Ratio="2" Source="$Program/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
      </Connections>"#;
    let xml = format!(
        r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" DelayTime="0" RiseTime="0" Freq="10" Depth="1" Phase="0" WaveFormType="9" Retrigger="1" Bipolar="1">
          <Connections>
            <SignalConnection Ratio="1" Source="$Program/Script Event Modulation 7" Destination="Depth" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <UserTable>{}</UserTable>
        </LFO>
        <ScriptEventModulation Name="Script Event Modulation 7" EventId="12" Bipolar="0"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127"><Oscillators>
          <SamplePlayer Bypass="0" SamplePath="./a.wav">{routes}</SamplePlayer>
          <SamplePlayer Bypass="0" SamplePath="./b.wav">{routes}</SamplePlayer>
        </Oscillators></Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#,
        points.join(" ")
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let blend = |want: fn(&ir::ModRoute) -> Option<ir::Source>| {
        let source = g.mods.iter().find_map(|m| want(&m.route)).unwrap();
        let ir::Source::Blend(n) = source else {
            panic!("{source:?}")
        };
        g.blends[usize::from(n)].clone()
    };
    let pitch = blend(|k| match k {
        ir::ModRoute {
            target: ir::ParamAddr::Pitch,
            source,
            span: semitones,
            ..
        } if *semitones == 2.0 => Some(*source),
        _ => None,
    });
    // The saw reads `1 − p`: entry 1 is the table's last point.
    let growl = &pitch.terms[0];
    assert_eq!(
        (growl.input.source, growl.amount, pitch.base),
        (ir::Source::Lfo(0), 1.0, 0.0)
    );
    let t = &growl.input.table;
    assert_eq!((t.len(), t[0], t[256]), (257, 0.0, 0.0));
    assert!((t[1] - 255.0 / 256.0).abs() < 1e-5);
    assert_eq!(growl.factors[0].input.source, ir::Source::Script(12));
    assert_eq!(growl.factors[0].depth, 1.0);
    // Gain: `1 − rk + rk·(m + 1)/2` as `1 − r + r·x'`, `x' = 1 − k/2 + (k/2)·m`.
    let gain = blend(|k| match k {
        ir::ModRoute {
            target: ir::ParamAddr::Volume,
            source,
            depth: intensity,
            ..
        } if *intensity == 0.5 => Some(*source),
        _ => None,
    });
    assert_eq!(gain.base, 1.0);
    let [growl, rest] = &gain.terms[..] else {
        panic!("{:?}", gain.terms)
    };
    assert_eq!(
        (growl.amount, rest.amount, rest.input.source),
        (0.5, -0.5, ir::Source::Constant)
    );
    assert_eq!((growl.factors.len(), rest.factors.len()), (2, 1));
    assert_eq!(
        (rest.factors[0].input.source, rest.factors[0].depth),
        (ir::Source::Key, -1.0)
    );
    // Both players' copies are carried once.
    assert_eq!(
        g.mods
            .iter()
            .filter(|m| matches!(
                m.route,
                ir::ModRoute {
                    target: ir::ParamAddr::Volume,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(
        out.diagnostics
            .iter()
            .all(|d| !d.feature.starts_with("modulation")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_mapped_bend_on_a_keygroups_gain_enters_at_half_past_its_mapper() {
    // VWinds' pitch-bend crossfade mappers swing −1..=1: the law takes them at `(y + 1)/2`.
    let xml = r#"<Program Gain="1">
      <Mappers><ControlSignalMapper Name="Mapper 1" Min="-1" Max="1">-1,0 1,0 1,0</ControlSignalMapper></Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="@PitchBend" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert_eq!(g.shapers[0].source, ir::Source::PitchBend);
    assert_eq!(g.shapers[0].table, [0.0, 1.0, 1.0]);
}

#[test]
fn a_mapped_gain_enters_at_half_past_its_mapper_only_when_the_mapper_is_bipolar() {
    // VWinds' AttacksMapper (`Min` −1) opens 0..=1 only re-centred; its
    // brightness bells (`Min` 0) sum to ~1 only as they are.
    let xml = r#"<Program Gain="1">
      <Mappers>
        <ControlSignalMapper Name="Mapper 1" Min="-1" Max="1">-1,0 1,0</ControlSignalMapper>
        <ControlSignalMapper Name="Mapper 2" Min="0" Max="1">0,5 1,0</ControlSignalMapper>
      </Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="1" Source="@MIDI CC 2" Destination="Gain" Mapper="Mapper 2" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let tables: Vec<_> = out.groups[0]
        .shapers
        .iter()
        .map(|s| (s.source, s.table.clone()))
        .collect();
    assert_eq!(
        tables,
        [
            (ir::Source::Controller(1), vec![0.0, 1.0]),
            (ir::Source::Controller(2), vec![0.5, 1.0]),
        ]
    );
}

#[test]
fn a_mapped_key_follow_on_a_ratio_centres_the_mapper_output() {
    // The binary centres bipolar KeyFollow even through a unipolar mapper:
    // VWinds' clarinet has this on CC 103's ratio.
    let xml = r#"<Program Gain="1">
      <Mappers><ControlSignalMapper Name="Mapper 1" Min="0" Max="1">0,0 1,0</ControlSignalMapper></Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="3" Source="@MIDI CC 103" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0">
                <Connections>
                  <SignalConnection Ratio="1" Source="@VoiceParam KeyFollow" Destination="Ratio" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
                </Connections>
              </SignalConnection>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let t = &out.groups[0].blends[0].terms[0].factors[0].input.table;
    assert_eq!((t[0], t[60], t[120]), (0.5, 0.75, 1.0));

    // The two saved Mapper 28 values surrounding key 49 in Bb Clarinet 2.
    // The binary evaluator and connection law return 0.61297661 there.
    let mut points = vec!["0"; 128];
    points[42] = "0,22258";
    points[43] = "0,232191";
    let saved = xml.replace("0,0 1,0", &points.join(" "));
    let doc = roxmltree::Document::parse(&saved).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let table = &out.groups[0].blends[0].terms[0].factors[0].input.table;
    assert!((table[49] - 0.612_976_6).abs() < 1e-6);
}

#[test]
fn a_live_macro_on_a_players_gain_scales_it_through_its_bipolar_mapper() {
    // VWinds' AttacksMapper: brightness (a bipolar macro CC 102 moves) on an
    // attack player's Gain through a `Min` −1 mapper, closed until the top.
    let xml = r#"<Program Gain="1">
      <Modulators><ConstantModulation Name="Macro 1" Bipolar="1" Value="0">
        <Connections><SignalConnection Ratio="1" Source="@MIDI CC 102" Destination="Value" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
      </ConstantModulation></Modulators>
      <Mappers><ControlSignalMapper Name="Mapper 1" Min="-1" Max="1">-1,0 -1,0 1,0</ControlSignalMapper></Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="1" Source="$Program/Macro 1" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert!(g.mods.iter().any(|m| matches!(m.route,
        ir::ModRoute { target: ir::ParamAddr::Volume, source: ir::Source::Shaped(0), depth: intensity, law: ir::RouteLaw::Gain(ir::Curve::Signed), .. }
            if intensity == 1.0
    )));
    assert_eq!(g.shapers[0].table, [0.0, 0.0, 1.0]);
    let ir::Source::Blend(b) = g.shapers[0].source else {
        panic!("{:?}", g.shapers[0])
    };
    assert_eq!(g.blends[usize::from(b)].base, 0.0);
    assert_eq!(
        g.blends[usize::from(b)].terms[0].input.source,
        ir::Source::Controller(102)
    );
}

#[test]
fn a_gain_one_player_has_alone_scales_its_zones_cells() {
    // VWinds' noise crossfade: CC 102 on each player through its own mapper.
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators>
            <SamplePlayer Bypass="0" SamplePath="./a.wav">
              <Connections>
                <SignalConnection Ratio="0.5" Source="@MIDI CC 102" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </SamplePlayer>
            <SamplePlayer Bypass="0" SamplePath="./b.wav"/>
          </Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    let cells: Vec<_> = g
        .mods
        .iter()
        .filter_map(|m| match m.route {
            ir::ModRoute {
                target: ir::ParamAddr::ZoneMix { zone, row, side },
                source,
                ..
            } => Some((source, zone, row, side)),
            _ => None,
        })
        .collect();
    let s = ir::Source::Shaped(0);
    assert_eq!(cells, [(s, 0, 0, 0), (s, 0, 0, 1)], "{:?}", g.zones[0].mix);
    assert_eq!(g.zones[0].mix, [[1.0, 1.0]]);
    assert!(g.zones[1].mix.is_empty());
    // `1 − 0.5 + 0.5·x` over the controller.
    assert_eq!(g.shapers[0].source, ir::Source::Controller(102));
    assert_eq!(g.shapers[0].table, [0.5, 1.0]);
    assert!(
        out.diagnostics.iter().all(|d| !d.feature.contains("Gain")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_macro_held_on_a_script_modulations_ratio_scales_its_bend() {
    // VWinds' release pitch drift: 2 st, scaled by "ReleasePitchDrift" at 0.7.
    let xml = r#"<Program Gain="1">
      <Modulators>
        <ScriptEventModulation Name="Script Event Modulation 1" EventId="2" Bipolar="0"/>
        <ConstantModulation Name="Macro 2" Bipolar="0" Value="0.7"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="2" Source="$Program/Script Event Modulation 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0">
                <Connections>
                  <SignalConnection Ratio="1" Source="$Program/Macro 2" Destination="Ratio" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
                </Connections>
              </SignalConnection>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let semitones: Vec<_> = out.groups[0]
        .mods
        .iter()
        .filter_map(|m| match m.route {
            ir::ModRoute {
                target: ir::ParamAddr::Pitch,
                source: ir::Source::Script(2),
                span: semitones,
                ..
            } => Some(semitones),
            _ => None,
        })
        .collect();
    assert_eq!(semitones.len(), 1);
    assert!((semitones[0] - 1.4).abs() < 1e-6, "{semitones:?}");
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn a_discrete_mapper_is_read_at_each_of_its_points() {
    // VWinds' pitch-bend crossfade mappers are Discrete: [ref] reads
    // point ⌊n·x⌋, at each saved point's own `x` that point.
    let xml = r#"<Program Gain="1">
      <Mappers><ControlSignalMapper Name="Mapper 1" Min="0" Max="1" Integer="0" Discrete="1">0,0 0,5 1,0</ControlSignalMapper></Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="@MIDI CC 2" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(out.groups[0].shapers[0].table, [0.0, 0.5, 1.0]);
}

#[test]
fn an_inverted_mapped_bend_reads_its_mapper_backwards() {
    // VWinds V2's bend on its EQ: `−x` before a mapper read at `(x + 1)/2`.
    let xml = r#"<Program Gain="1">
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <DigitalEq Bypass="0" GainScale="0" Enabled1="1" Type1="6" Slope1="0" Freq1="261.6" Gain1="-6" Bandwidth1="0.4">
              <Mappers>
                <ControlSignalMapper Name="Mapper 51" Min="-1" Max="1">-1,0 0,5 1,0</ControlSignalMapper>
              </Mappers>
              <Connections>
                <SignalConnection Ratio="0.3" Source="@PitchBend" Destination="GainScale" Mapper="Mapper 51" ConnectionMode="0" Bypass="0" Inverted="1"/>
              </Connections>
            </DigitalEq>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let term = &out.buses.last().unwrap().blends[0].terms[0];
    assert_eq!(term.input.source, ir::Source::PitchBend);
    assert_eq!(term.input.table, [1.0, 0.5, -1.0]);
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn a_wheel_opens_a_phasor_through_its_power_law() {
    // AO Dancing Bartok: Depth 0, the wheel adds up to 1; out is
    // `(x + d·y)/√(1 + d²)`, so wet and dry both end at 1/√2.
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0">
        <Inserts><Phasor Bypass="0" SyncToHost="0" Speed="0.5" MinFreq="200" MaxFreq="3000" Feedback="0" Depth="0" Spread="1" Order="4" LFOSHape="0">
          <Connections>
            <SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Depth" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
        </Phasor></Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let b = &out.buses[1];
    let tables: Vec<_> = b
        .mods
        .iter()
        .map(|m| {
            let ir::ModRoute {
                target: ir::ParamAddr::EffectParam { param, .. },
                source: ir::Source::Blend(n),
                ..
            } = *m
            else {
                panic!("{m:?}");
            };
            let t = &b.blends[usize::from(n)].terms[0].input;
            assert_eq!(t.source, ir::Source::Controller(1));
            (param, t.table[0], *t.table.last().unwrap())
        })
        .collect();
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert_eq!(tables.len(), 2, "{tables:?}");
    let (wet, dry) = (tables[0], tables[1]);
    assert_eq!(
        (wet.0, dry.0),
        (ir::EffectParam::Output, ir::EffectParam::Dry)
    );
    assert!(wet.1 == 0.0 && (wet.2 - half).abs() < 1e-6, "{wet:?}");
    assert!(
        dry.1 == 0.0 && (dry.2 - (half - 1.0)).abs() < 1e-6,
        "{dry:?}"
    );
    assert!(
        out.diagnostics
            .iter()
            .all(|d| d.feature != "modulation Depth")
    );
}

#[test]
fn provenance_is_opt_in_and_keeps_actual_group_and_zone_results() {
    let xml = r#"<Program Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup Gain="0.5" Pan="0.25"><Oscillators><SamplePlayer Gain="1" CoarseTune="2" SamplePath="./a.wav"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let plain = translate(doc.root_element(), "", &Stub, &|_| Vec::new()).unwrap();
    let (observed, records) =
        kontra_law::collect(|| translate(doc.root_element(), "", &Stub, &|_| Vec::new()));
    let observed = observed.unwrap();
    assert_eq!(
        format!("{:?}", plain.groups),
        format!("{:?}", observed.groups)
    );
    let group = records
        .iter()
        .find(|r| r.id.0 == "uvi.keygroup_gain_pan_tune.v1")
        .unwrap();
    assert!(group.location.ends_with("/Keygroup"));
    assert!(group.input.contains("0.25"));
    assert!(group.output.contains("0.25"));
    assert!(
        records
            .iter()
            .any(|r| r.id.0 == "uvi.zone_gain_pan_tune.v1" && r.output.contains("2.0"))
    );
}

#[test]
fn a_feedback_machine_runs_its_chain_and_mixes_it_with_its_input() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup>
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
      <Auxs><AuxEffect Name="Aux3" Bypass="0" Gain="1" PreInsert="1">
        <Inserts><FeedbackMachine Bypass="0" DelayTime="0.004" Feedback="0" Mix="0.25"><Chains>
          <AuxEffect Name="Chain1" Bypass="0" Gain="1" Pan="0"><Inserts>
            <Drive Bypass="0" DriveAmount="0.4" Mode="0"/>
            <CombFilter Bypass="0" Mode="0" Freq="40" Q="0.9" KeyTracking="0"/>
            <XpanderFilter Bypass="0" Freq="800" Q="0" Mode="8" DistortionType="0" Drive="-20" Fat="0" Algorithm="0"/>
          </Inserts></AuxEffect>
        </Chains></FeedbackMachine></Inserts>
      </AuxEffect></Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let kinds: Vec<_> = out
        .buses
        .iter()
        .flat_map(|b| b.inserts.iter().flatten().map(|e| e.kind.clone()))
        .collect();
    assert!(matches!(kinds[0], ir::EffectKind::Shaper(_)), "{kinds:?}");
    assert!(matches!(kinds[1], ir::EffectKind::CombBank(_)), "{kinds:?}");
    assert!(matches!(kinds[2], ir::EffectKind::Filter(_)), "{kinds:?}");
    // The chain joins at the Mix, the input at the rest.
    let levels: Vec<f32> = out
        .buses
        .iter()
        .flat_map(|b| b.sends.iter().map(|s| s.level))
        .filter(|l| *l < 1.0)
        .collect();
    assert!(
        levels == [0.25, 0.75] || levels == [0.75, 0.25],
        "{levels:?}"
    );
    assert!(
        out.diagnostics
            .iter()
            .all(|d| !d.feature.starts_with("insert")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_scripted_feedback_machine_keeps_both_routes_at_full_wet() {
    let xml = r#"<Program>
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        Program.layers[1].inserts[1]:setParameter("Mix", 0.25)
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer><Inserts><FeedbackMachine Mix="1"><Chains>
        <AuxEffect Name="Chain"><Inserts><Gain Volume="0.5"/></Inserts></AuxEffect>
      </Chains></FeedbackMachine></Inserts></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let tree = &out.scripts[0]
        .data
        .iter()
        .find(|(n, _)| n == "__program.lua")
        .unwrap()
        .1;
    let rest = std::str::from_utf8(tree)
        .unwrap()
        .split_once("rack_mix={")
        .unwrap()
        .1;
    let (shares, _) = rest.split_once('}').unwrap();
    let (chains, direct) = shares.split_once(',').unwrap();
    let chains: usize = chains.parse().unwrap();
    let direct: usize = direct.parse().unwrap();
    for (bus, gain) in [(chains, 1.0), (direct, 0.0)] {
        assert!(matches!(out.buses[bus].inserts[0].as_ref().unwrap().kind,
            ir::EffectKind::Gain(g) if g == gain));
        assert!(
            out.buses
                .iter()
                .take(bus)
                .any(|b| b.sends.iter().any(|s| s.bus == bus))
        );
        assert!(
            out.buses[bus].sends[0].bus > bus,
            "engine only sends forward"
        );
    }
    assert_eq!(
        out.buses[chains].sends[0].bus,
        out.buses[direct].sends[0].bus
    );
}

#[test]
fn a_routed_eq_exposes_band_five_after_the_first_slot() {
    let xml = r#"<Program>
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        Program.auxs[1].inserts[2]:setParameter("Freq6", 2000)
      ]]></script></ScriptProcessor></Scripts>
      <Auxs><AuxEffect PreInsert="1"><Inserts>
        <Gain Volume="1"/>
        <DigitalEq Enabled1="1" Type1="0" Enabled2="1" Enabled3="1" Enabled4="1"
          Enabled5="1" Enabled6="1" Freq6="1100" Slope6="1"/>
      </Inserts></AuxEffect></Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let tree = &out.scripts[0]
        .data
        .iter()
        .find(|(n, _)| n == "__program.lua")
        .unwrap()
        .1;
    let tree = std::str::from_utf8(tree).unwrap();
    assert!(tree.contains(r#"["Freq6"]=4,"#), "{tree}");
    assert!(tree.contains("routed_knobs={1,{2,K[1]}}"), "{tree}");
    assert!(
        out.slot_models
            .iter()
            .any(|(at, slot, m)| *at == ir::RackAt::Bus(0)
                && *slot == 2
                && m.id == super::models::ids::DIGITAL_EQ),
        "{:?}",
        out.slot_models
    );
}

#[test]
fn sampled_reverb_cache_keeps_distinct_attribute_boundaries() {
    let xml = r#"<Program>
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        Program.inserts[1]:setParameter("Wet", 0.5)
      ]]></script></ScriptProcessor></Scripts>
      <Inserts>
        <SampledReverb SamplePath="./a.wav" Wet="0.5" DisplayName="Hall NormalizePower=1"/>
        <SampledReverb SamplePath="./a.wav" Wet="0.5" DisplayName="Hall" NormalizePower="1"/>
        <SampledReverb SamplePath="./a.wav" Wet="0.5" DisplayName="Hall" NormalizePower="1"/>
      </Inserts>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(out.slot_models.len(), 3);
    // Slot 0 has NormalizePower=0 (inside DisplayName string only); slots 1 & 2 have NormalizePower=1.
    assert_eq!(
        out.slot_models[0].2.saved.as_ref(),
        &[0.5, 0.0, 0.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        out.slot_models[1].2.saved.as_ref(),
        &[0.5, 0.0, 1.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        out.slot_models[2].2.saved.as_ref(),
        &[0.5, 0.0, 1.0, 0.0, 0.0, 0.0]
    );
}

#[test]
fn a_held_macro_on_an_inserts_freq_leaves_the_saved_value_unreported() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup>
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
      <Inserts><FeedbackMachine Bypass="0" Feedback="0" Mix="1">
        <ControlSignalSources><ConstantModulation Name="Macro 1" Value="0.1"/></ControlSignalSources>
        <Chains><AuxEffect Name="Chain1" Bypass="0" Gain="1" Pan="0"><Inserts>
          <CombFilter Bypass="0" Mode="0" Freq="39.9" Q="0.9" KeyTracking="0"><Connections>
            <SignalConnection Name="c" Ratio="1" Source="./../../Macro 1" Destination="Freq" ConnectionMode="1" Bypass="0" Inverted="0"/>
          </Connections></CombFilter>
        </Inserts></AuxEffect></Chains>
      </FeedbackMachine></Inserts>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn a_second_order_digital_eq_peak_is_the_bell_and_a_steeper_one_is_reported() {
    let eq = |slope: u8| {
        let xml = format!(
            r#"<Program Gain="1"><Inserts>
              <DigitalEq Bypass="0" Enabled1="1" Type1="6" Slope1="{slope}" Freq1="1000" Gain1="3" Bandwidth1="1"/>
            </Inserts></Program>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap()
    };
    assert!(eq(1).diagnostics.is_empty(), "{:?}", eq(1).diagnostics);
    let steep = eq(3);
    assert!(
        !steep
            .diagnostics
            .iter()
            .any(|d| d.feature == "DigitalEq band order")
    );
    let Some(ir::EffectKind::Eq(bells)) = steep.inserts[0].as_ref().map(|e| &e.kind) else {
        panic!("expected Eq: {:?}", steep.inserts);
    };
    assert_eq!(bells[0].shape, ir::Shape::Peak);
    assert_eq!(bells[1].shape, ir::Shape::Peak);
    assert!((bells[0].gain_db - 1.5).abs() < 1e-6);
    assert!((bells[1].gain_db - 1.5).abs() < 1e-6);
}

#[test]
fn an_lfo_and_a_step_envelope_on_a_sends_gain_run_free_on_its_bus() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0">
        <BusRouters>
          <BusRouter Name="S0" Bypass="0" Gain="1" Destination="../../Aux3" PreFader="1"><Connections>
            <SignalConnection Name="a" Ratio="0.5" Source="$Program/LFO 1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Name="b" Ratio="1" Source="$Program/Step Envelope 1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections></BusRouter>
        </BusRouters>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
      <ControlSignalSources>
        <LFO Name="LFO 1" Bypass="0" WaveFormType="0" Freq="2" Bipolar="1" Retrigger="1" Depth="1"/>
        <StepEnvelope Name="Step Envelope 1" Bypass="0" Freq="1" NumSteps="2" Levels="1 0" Retrigger="0" SyncToHost="0"/>
      </ControlSignalSources>
      <Auxs><AuxEffect Name="Aux3" Bypass="0" Gain="1" PreInsert="1"/></Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(
        out.diagnostics
            .iter()
            .all(|d| d.feature != "modulation Gain"),
        "{:?}",
        out.diagnostics
    );
    let layer = out.buses.iter().find(|b| !b.lfos.is_empty()).unwrap();
    assert_eq!(layer.lfos.len(), 2);
    assert!(layer.lfos.iter().all(|l| l.clock == ir::Clock::Free));
}

#[test]
fn a_step_envelopes_smooth_is_a_live_one_pole_of_smooth_over_ln_3_seconds() {
    let step = |smooth: &str| {
        let xml = format!(
            r#"<StepEnvelope Name="S" Bypass="0" Freq="0.25" NumSteps="2" Levels="1 0" Retrigger="0" SyncToHost="1" Smooth="{smooth}"/>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        modulation::steps(doc.root_element()).unwrap()
    };
    let (held, glide) = (step("0"), step("0.0845"));
    assert_eq!(held.2, 0.0);
    assert!((glide.2 - 0.0845 / 3f32.ln()).abs() < 1e-6);
    // The table stays the held levels: the engine glides it at the tempo.
    assert_eq!(held.1, glide.1);
    // A one-pole after a step from 0 to 1 reaches 2/3 in `Smooth` seconds.
    let t = ir::Transfer {
        smooth_s: glide.2,
        ..Default::default()
    };
    let at = |back: f32| Some(if back < 0.0845 { 1.0 } else { 0.0 });
    let v = t.smoothed(at).unwrap();
    assert!((v - 0.667).abs() < 0.06, "{v}");
}

#[test]
fn an_lfo_on_a_bus_flangers_mix_and_speed_moves_them_live() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup>
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
      </Keygroup></Keygroups>
      <Inserts><Flanger Name="F" Bypass="0" SyncToHost="0" Speed="0.4" Feedback="0.4" DelayTime="0.2" Depth="0.5" Mix="0.5"><Connections>
        <SignalConnection Name="m" Ratio="0.3" Source="$Program/LFO 1" Destination="Mix" ConnectionMode="0" Bypass="0" Inverted="0"/>
        <SignalConnection Name="s" Ratio="0.3" Source="$Program/LFO 1" Destination="Speed" ConnectionMode="0" Bypass="0" Inverted="0"/>
      </Connections></Flanger></Inserts>
      </Layer></Layers>
      <ControlSignalSources>
        <LFO Name="LFO 1" Bypass="0" WaveFormType="0" Freq="2" Bipolar="1" Retrigger="0" Depth="1"/>
      </ControlSignalSources>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(
        out.diagnostics
            .iter()
            .all(|d| !d.feature.starts_with("modulation")),
        "{:?}",
        out.diagnostics
    );
    let bus = out.buses.iter().find(|b| !b.lfos.is_empty()).unwrap();
    let params: Vec<_> = bus
        .mods
        .iter()
        .filter_map(|m| match *m {
            ir::ModRoute {
                target: ir::ParamAddr::EffectParam { param, .. },
                ..
            } => Some(param),
            _ => None,
        })
        .collect();
    assert!(params.contains(&ir::EffectParam::ModRate), "{params:?}");
}

#[test]
fn a_keygroup_comb_runs_per_voice_with_its_freq_routed() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
          <Inserts>
            <CombFilter Name="InsertFX3" Bypass="0" Mode="0" Freq="1008.4754" Q="0.5" KeyTracking="0">
              <Connections>
                <SignalConnection Ratio="0.5" Source="@MIDI CC 1" Destination="Freq" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </CombFilter>
          </Inserts>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let g = &out.groups[0];
    assert!(matches!(
        g.inserts[0].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Comb(c)) if (c.hz - 1008.4754).abs() < 1e-2 && c.feedback == 0.5
    ));
    assert!(g.mods.iter().any(|m| matches!(
        m.route,
        ir::ModRoute {
            target: ir::ParamAddr::FilterCutoff { insert: 0 },
            law: ir::RouteLaw::Linear,
            ..
        }
    )));
    assert!(
        out.diagnostics
            .iter()
            .all(|d| !d.feature.contains("Comb") && !d.feature.contains("Freq")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn a_script_knob_follows_an_lfo_and_an_inverted_controller_at_control_rate() {
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" WaveFormType="0" Freq="2" Depth="1" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0" RiseTime="0"/>
      </ControlSignalSources>
      <Scripts><ScriptProcessor Name="EventProcessor0" Bypass="0" API_version="21" Rate="0.25" Tone="0.5">
        <script><![CDATA[--]]></script>
        <Connections>
          <SignalConnection Ratio="0.5" Source="$Program/LFO 1" Destination="Rate" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          <SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Tone" Mapper="" ConnectionMode="0" Bypass="0" Inverted="1"/>
          <SignalConnection Ratio="1" Source="@MIDI CC 2" Destination="Tone" Mapper="" ConnectionMode="1" Bypass="0" Inverted="0"/>
        </Connections>
      </ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"/></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let [rate, tone, scaled] = &out.knob_mods[..] else {
        panic!("{:?}", out.knob_mods)
    };
    assert_eq!((rate.name.as_str(), tone.name.as_str()), ("Rate", "Tone"));
    assert_eq!(out.knob_lfos.len(), 1);
    let ir::Source::Blend(t) = tone.source else {
        panic!("{:?}", tone.source)
    };
    let term = &out.knob_blends[usize::from(t)].terms[0];
    assert_eq!(term.input.source, ir::Source::Controller(1));
    assert_eq!(term.input.table, vec![1.0, 0.0]);
    // A multiplicative one scales the place by `1 − 1 + x`: `f − 1 = x − 1`.
    assert!(scaled.scale && !tone.scale);
    let ir::Source::Blend(t) = scaled.source else {
        panic!("{:?}", scaled.source)
    };
    let table = &out.knob_blends[usize::from(t)].terms[0].input.table;
    assert_eq!(table.len(), 2, "exact 2-point table without resampling");
    assert!(
        (table[0] + 1.0).abs() < 1e-6 && table[1].abs() < 1e-6,
        "{table:?}"
    );
}

#[test]
fn rising_lfo_with_mapper_preserves_exact_breakpoints_without_resampling() {
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" WaveFormType="0" Freq="2" Depth="0.6" Phase="0" Retrigger="1" Bipolar="1" DelayTime="0.1" RiseTime="0.5"/>
      </ControlSignalSources>
      <Mappers>
        <ControlSignalMapper Name="CustomMap" Min="0" Max="1">0,0 0,2 0,9 0,3 1,0</ControlSignalMapper>
      </Mappers>
      <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127">
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"><Connections>
          <SignalConnection Ratio="12" Source="$Program/LFO 1" Destination="Pitch" Mapper="CustomMap" ConnectionMode="0" Bypass="0" Inverted="0"/>
        </Connections></SamplePlayer></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let group = &out.groups[0];
    // The exact 5-point mapper table is preserved verbatim (zero resampling!).
    assert_eq!(group.shapers.len(), 1);
    assert_eq!(group.shapers[0].table, vec![0.0, 0.2, 0.9, 0.3, 1.0]);
    assert_eq!(group.shapers[0].source, ir::Source::Lfo(0));
    // Depth 0.6 is folded into the rise envelope's target level without resampling the table.
    assert_eq!(group.envelopes.len(), 1);
    let rise = &group.envelopes[0];
    assert!((rise.points.last().unwrap().level - 0.6).abs() < 1e-6);
}

#[test]
fn a_layers_custom_polyphony_and_mono_play_mode_limit_its_notes() {
    // VWinds' sustain layer: 2 notes, its keygroup sounding 2 zones (a
    // bundle); a Mono Portamento layer: a legato line that glides.
    let xml = r#"<Program Gain="1">
      <Layers>
        <Layer Gain="1" Pan="0" CustomPolyphony="2" PlayMode="0"><Keygroups>
          <Keygroup><Oscillators><SamplePlayer SamplePath="./*a.wav*b.wav"/></Oscillators></Keygroup>
        </Keygroups></Layer>
        <Layer Gain="1" Pan="0" CustomPolyphony="0" PlayMode="3" DisplayName="Lead" PortamentoTime="4.8317227" PortamentoMode="1" PortamentoCurve="0.5"><Keygroups>
          <Keygroup><Oscillators><SamplePlayer SamplePath="./c.wav"/></Oscillators></Keygroup>
        </Keygroups></Layer>
        <Layer Gain="1" Pan="0" CustomPolyphony="0" PlayMode="0"><Keygroups>
          <Keygroup><Oscillators><SamplePlayer SamplePath="./d.wav"/></Oscillators></Keygroup>
        </Keygroups></Layer>
      </Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let limits: Vec<_> = out
        .groups
        .iter()
        .map(|g| g.voice_group.map(|v| out.voice_groups[v].voices))
        .collect();
    assert_eq!(limits, [Some(2), Some(1), None]);
    assert!(out.voice_groups.iter().all(|v| v.per_note));
    // The bundle's keygroup sounds both members for a note.
    assert_eq!(out.groups[0].zones.len(), 2, "{:?}", out.groups[0].zones);
    let lead = &out.voice_groups[1];
    assert!(lead.legato && lead.returns && !out.voice_groups[0].legato);
    assert_eq!(
        out.groups[1].glide,
        Some(ir::Glide {
            scope: 0,
            depth: 1.0,
            range: f32::INFINITY,
            from_heard: false,
            seconds: 4.831_722_7,
            per_semitone: true,
            legato: true,
            resume: true,
            curve: 0.5,
        })
    );
    assert_eq!(out.groups[0].glide, None);
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("Portamento") || d.feature.contains("PlayMode")),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn split_keygroup_tuning_and_script_routes_follow_their_owners() {
    let xml = r#"<Program>
      <ControlSignalSources>
        <ScriptEventModulation Name="All" EventId="1"/>
        <ScriptEventModulation Name="LayerPitch" EventId="2"/>
        <ScriptEventModulation Name="Level" EventId="3"/>
        <ScriptEventModulation Name="SamplePitch" EventId="4"/>
      </ControlSignalSources>
      <Connections><SignalConnection Source="$Program/All" Destination="Gain" Ratio="1"/></Connections>
      <Layers><Layer>
        <EventProcessors><MicroTuner>Quarter tone
          2
          150.0
          200.0
        </MicroTuner></EventProcessors>
        <Connections><SignalConnection Source="$Program/LayerPitch" Destination="Pitch" Ratio="2"/></Connections>
        <Keygroups><Keygroup LowKey="61" HighKey="61">
          <Connections><SignalConnection Source="$Program/Level" Destination="Gain" Ratio="1"/></Connections>
          <Oscillators>
            <SamplePlayer SamplePath="./a.wav"><Connections>
              <SignalConnection Source="$Program/SamplePitch" Destination="Pitch" Ratio="7"/>
            </Connections></SamplePlayer>
            <MinBlepGenerator Waveform="3"/>
          </Oscillators>
        </Keygroup></Keygroups>
      </Layer><Layer><Keygroups><Keygroup LowKey="61" HighKey="61">
        <Oscillators><MinBlepGenerator Waveform="0"/></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    use ir::ParamAddr::{Pitch, Volume};
    let expected = [(1, Volume), (2, Pitch), (3, Volume), (4, Pitch)];
    let [sample, synth, other] = out.groups.as_slice() else {
        panic!("expected a split keygroup and a separate layer");
    };
    for (group, tuning, scope) in [
        (sample, 0.5, &expected[..]),
        (synth, 0.5, &expected[..3]),
        (other, 0.0, &expected[..1]),
    ] {
        assert_eq!(group.zones[0].tune, tuning);
        let routes: Vec<_> = group
            .mods
            .iter()
            .filter_map(|m| match m.route.source {
                ir::Source::Script(id) => Some((id, m.route.target)),
                _ => None,
            })
            .collect();
        assert_eq!(routes, scope);
    }
}

#[test]
fn empty_sample_player_loads_its_own_settings_with_or_without_synth_siblings() {
    let silent = r#"<SamplePlayer SamplePath="./a.wav" Bypass="1" CoarseTune="12"/>"#;
    let empty = r#"<SamplePlayer SamplePath="" Gain="0.5" BaseNote="53" CoarseTune="-3" FineTune="25" Reverse="1" UseLoop="0"/>"#;
    let synth = r#"<MinBlepGenerator Waveform="3"/>"#;
    for (players, slot, siblings) in [
        (format!("{silent}{empty}"), 1, 0),
        (format!("{empty}{synth}{synth}"), 0, 2),
        (format!("{synth}{empty}"), 1, 1),
    ] {
        let xml = format!(
            r#"<Program>
          <Scripts><ScriptProcessor><script>-- onLoad</script></ScriptProcessor></Scripts>
          <Layers><Layer><Keygroups><Keygroup LowKey="37" HighKey="49"><Oscillators>
            {players}
          </Oscillators></Keygroup></Keygroups></Layer></Layers></Program>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let out = translate(doc.root_element(), "Presets", &Stub, &|script| {
            if siblings > 0 {
                let (_, module) = script
                    .data
                    .iter()
                    .find(|(name, _)| name == "__program.lua")
                    .unwrap();
                let tree = std::str::from_utf8(module).unwrap();
                assert!(tree.contains(&format!("[{slot}]={{0,}}")), "{tree}");
            }
            vec![Swap {
                group: 0,
                slot,
                path: "new-looped.wav".into(),
                root: None,
            }]
        })
        .unwrap();
        assert_eq!(out.groups.len(), siblings + 1, "{players}");
        assert!(out.groups[0].generator.is_none());
        let zone = out.groups[0].zones.iter().find(|z| z.slot == slot).unwrap();
        assert_eq!(
            (zone.keys.clone(), zone.root, zone.tune),
            (37..=49, 53, -2.75)
        );
        assert_eq!(zone.volume_db, db(0.5));
        assert!(zone.reverse && zone.loops.is_empty());
        assert!(out.samples[zone.sample].name.ends_with("new-looped.wav"));
        for group in &out.groups[1..] {
            assert!(group.generator.is_some());
            assert_eq!(group.zones.len(), 1);
            assert_ne!(group.zones[0].slot, slot);
        }
    }
}

#[test]
fn split_keygroup_empty_sample_slots_use_the_base_sample_group() {
    let doc = roxmltree::Document::parse(
        r#"<Program>
      <Scripts><ScriptProcessor><script>-- onLoad</script></ScriptProcessor></Scripts>
      <Layers><Layer><Keygroups><Keygroup LowKey="37" HighKey="49"><Oscillators>
        <SamplePlayer SamplePath="./a.wav"/>
        <SamplePlayer SamplePath="" Bypass="1"/>
        <SampleMappingOscillator/>
        <MinBlepGenerator Waveform="3"/>
      </Oscillators></Keygroup></Keygroups></Layer></Layers></Program>"#,
    )
    .unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|script| {
        let (_, module) = script
            .data
            .iter()
            .find(|(name, _)| name == "__program.lua")
            .unwrap();
        let tree = std::str::from_utf8(module).unwrap();
        assert!(
            tree.contains("osc_groups={[0]={0,},[1]={0,},[2]={0,},[3]={1,},}"),
            "{tree}"
        );
        [1, 2]
            .map(|slot| Swap {
                group: 0,
                slot,
                path: format!("new{slot}.wav"),
                root: Some(45),
            })
            .into()
    })
    .unwrap();
    let [sample, synth] = out.groups.as_slice() else {
        panic!("missing split groups")
    };
    assert_eq!(sample.zones.len(), 3);
    for (slot, zone) in sample.zones.iter().enumerate().skip(1) {
        assert_eq!(
            (usize::from(zone.slot), zone.keys.clone(), zone.root),
            (slot, 37..=49, 45)
        );
        assert!(
            out.samples[zone.sample]
                .name
                .ends_with(&format!("new{slot}.wav"))
        );
        assert_eq!(zone.volume_db == SILENT_OSC_DB, slot == 1);
    }
    assert_eq!(synth.zones.len(), 1);
    assert_eq!(synth.zones[0].slot, 3);
}

#[test]
fn split_keygroup_lua_binds_modulators_inserts_and_oscillator_owners() {
    let xml = r#"<Program>
      <Scripts><ScriptProcessor><script>Program.layers[1].keygroups[2].inserts[1]:setParameter("Freq", 700)</script></ScriptProcessor></Scripts>
      <Layers><Layer>
        <ControlSignalSources>
          <DAHDSR Name="Amp" AttackTime="0.1"/>
          <AHD Name="Sweep" DecayTime="0.3"/>
          <LFO Name="Motion" WaveFormType="3" Freq="2" Depth="1" Retrigger="1" Bipolar="1"/>
        </ControlSignalSources>
        <Keygroups>
          <Keygroup><Oscillators><MinBlepGenerator Waveform="0"/></Oscillators></Keygroup>
          <Keygroup>
            <Connections>
              <SignalConnection Source="$Layer/Amp" Destination="Gain" Ratio="1"/>
              <SignalConnection Source="$Layer/Sweep" Destination="Pan" Ratio="1"/>
              <SignalConnection Source="$Layer/Motion" Destination="Pan" Ratio="1"/>
            </Connections>
            <Inserts><OnePole Freq="1200"/></Inserts>
            <Oscillators>
              <MinBlepGeneratorStack Waveform1="0" Gain1="1" Waveform2="3" Gain2="1" Waveform3="0" Gain3="1"/>
              <MinBlepGenerator Waveform="4"/>
            </Oscillators>
          </Keygroup>
        </Keygroups>
      </Layer></Layers></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let (_, bytes) = out.scripts[0]
        .data
        .iter()
        .find(|(name, _)| name == "__program.lua")
        .unwrap();
    let tree = std::str::from_utf8(bytes).unwrap();
    assert!(tree.contains(",group=0,oscillators="), "{tree}");
    assert!(
        tree.contains(",group=1,group_last=3,osc_groups={[0]={1,2,},[1]={3,},}"),
        "{tree}"
    );
    assert_eq!(tree.matches("group_last=").count(), 1);
    for copy in [
        r#"env={"DAHDSR",{1,-1},{2,-1},{3,-1}}"#,
        r#"env={"AHD",{1,0},{2,0},{3,0}}"#,
        r#"lfo={"LFO",{1,0},{2,0},{3,0}}"#,
    ] {
        assert!(tree.contains(copy), "{copy} in {tree}");
    }
    assert!(tree.contains("fx={0,1,0},knobs=K[1]"), "{tree}");
    assert!(tree.contains(r#"["Freq"]=0,"#), "{tree}");
    assert_eq!(out.slot_models.len(), 3);
    for (id, (rack, slot, model)) in (1..=3).zip(&out.slot_models) {
        assert_eq!((*rack, *slot), (ir::RackAt::Group(id), 0));
        let mut values = model.saved.clone();
        values[0] = 700.0;
        let Some(ir::EffectKind::Filter(filter)) = model.build(&values) else {
            panic!("group {id} lacks its OnePole model");
        };
        assert!((filter.hz - 700.0).abs() < 0.01);
    }
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("oscillator and insert controls"))
    );
}

#[test]
fn the_tree_names_each_envelope_and_lfo_a_script_may_set() {
    // AO's Part.lua: `modulations["DAHDSR 1"]:setParameter("AttackTime", v)`
    // on the amplitude envelope, `"AHD 1"` on the pitch envelope.
    let xml = r#"<Program Name="p">
      <Scripts><ScriptProcessor Name="EventProcessor0" Bypass="0" API_version="21"><script><![CDATA[--]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <ControlSignalSources>
          <DAHDSR Name="DAHDSR 1" Bypass="0" AttackTime="0.1" SustainLevel="1" ReleaseTime="0.5"/>
          <AHD Name="AHD 1" Bypass="0" AttackTime="0" HoldTime="0" DecayTime="0.3"/>
          <AHD Name="AHD 2" Bypass="0" AttackTime="0" HoldTime="0" DecayTime="0.3"/>
          <LFO Name="LFO 1" Bypass="0" WaveFormType="3" Freq="2" Depth="1" Retrigger="1" Bipolar="1"/>
        </ControlSignalSources>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="$Layer/DAHDSR 1" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="12" Source="$Layer/AHD 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              <SignalConnection Ratio="12" Source="$Layer/AHD 2" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              <SignalConnection Ratio="1" Source="$Layer/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    // Alike AHDs a script may set apart: a copy each.
    assert_eq!(
        out.groups[0].envelopes.len(),
        2,
        "{:?}",
        out.groups[0].envelopes
    );
    // UVI's RampUp is the rising ramp.
    assert_eq!(out.groups[0].lfos[0].wave, ir::Wave::Ramp);
    let tree = out.scripts[0]
        .data
        .iter()
        .find(|(name, _)| name == "__program.lua");
    let tree = String::from_utf8_lossy(&tree.unwrap().1).into_owned();
    for copy in [
        r#"env={"DAHDSR",{0,-1}}"#,
        r#"env={"AHD",{0,0}}"#,
        r#"env={"AHD",{0,1}}"#,
        r#"lfo={"LFO",{0,0}}"#,
    ] {
        assert!(tree.contains(copy), "{copy} in {tree}");
    }
}

#[test]
fn a_zone_plays_the_loop_its_sample_file_declares() {
    // AO's sustains: no playback options, a forward loop in the file.
    let xml = r#"<Program Name="p"><Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./looped.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let loops = &out.groups[0].zones[0].loops;
    assert_eq!(
        loops.iter().map(|l| (l.start, l.end)).collect::<Vec<_>>(),
        [(500, 1000)]
    );
    assert!(!loops[0].until_release);
}

#[test]
fn a_players_note_tracking_is_kept_as_saved() {
    // VWinds' contrabassoon: 1.008203 semitones a key, not 1.
    let xml = r#"<Program Name="p"><Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" NoteTracking="1.008203" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(out.groups[0].keytrack, 1.008203);
}

#[test]
fn playback_options_preserve_file_loops_unless_disabled_on_load_and_swap() {
    let xml = r#"<Program Name="p">
        <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[--]]></script></ScriptProcessor></Scripts>
        <Layers><Layer><Keygroups><Keygroup><Oscillators>
          <SamplePlayer Bypass="0" SamplePath="./looped.wav"><PlaybackOptions LoopMode="0"/></SamplePlayer>
          <SamplePlayer Bypass="0" SamplePath="./plain.wav"/>
          <SamplePlayer Bypass="0" SamplePath="./looped.wav"><PlaybackOptions Start="100"/></SamplePlayer>
        </Oscillators></Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let initial = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let zones = &initial.groups[0].zones;
    // LoopMode="0" explicitly disables looping.
    assert!(zones[0].loops.is_empty());
    assert!(zones[1].loops.is_empty());
    // PlaybackOptions without LoopMode="0" preserves embedded file loops and carries Start.
    assert_eq!(zones[2].loops.len(), 1);
    assert_eq!(zones[2].start, 100);
    let swapped = translate(doc.root_element(), "Presets", &Stub, &|_| {
        [
            (0, "new-looped.wav"),
            (1, "new-looped.wav"),
            (2, "new-looped.wav"),
        ]
        .into_iter()
        .map(|(slot, path)| Swap {
            group: 0,
            slot,
            path: path.into(),
            root: None,
        })
        .collect()
    })
    .unwrap();
    let zones = &swapped.groups[0].zones;
    assert!(
        swapped.samples[zones[0].sample]
            .name
            .ends_with("new-looped.wav")
    );
    assert!(zones[0].loops.is_empty());
    assert_eq!(zones[1].loops, initial.groups[0].zones[2].loops);
    assert_eq!(zones[2].loops, initial.groups[0].zones[2].loops);
}

/// Augmented Orchestra's risers: the script loads one sample a key, and the
/// bank lacks one of them (`D#2`). UVI's load fails for that key alone and
/// its oscillator keeps the saved sample, so one gap in a loaded set is
/// audible, not broken; a script that loads nothing at all stays broken.
#[test]
fn a_script_sample_the_bank_lacks_is_audible_when_its_set_loads() {
    let xml = r#"<Program Name="p">
        <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[--]]></script></ScriptProcessor></Scripts>
        <Layers><Layer><Keygroups>
          <Keygroup LowKey="38" HighKey="38"><Oscillators><SamplePlayer Bypass="0" SamplePath="./t.wav"/></Oscillators></Keygroup>
          <Keygroup LowKey="39" HighKey="39"><Oscillators><SamplePlayer Bypass="0" SamplePath="./t.wav"/></Oscillators></Keygroup>
        </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let impact = |paths: &[(u32, &str)]| {
        let out = translate(doc.root_element(), "Presets", &Stub, &|_| {
            (paths.iter())
                .map(|&(group, path)| Swap {
                    group,
                    slot: 0,
                    path: path.into(),
                    root: None,
                })
                .collect()
        })
        .unwrap();
        (out.diagnostics.iter())
            .find(|d| d.feature == "script sample")
            .map(|d| d.impact)
    };
    assert_eq!(
        impact(&[(0, "riser-D2.wav"), (1, "missing-D#2.wav")]),
        Some(ir::Impact::Audible)
    );
    assert_eq!(impact(&[(1, "missing-D#2.wav")]), Some(ir::Impact::Broken));
}

/// A keygroup with `connections` on LFO 1 (`lfo` attributes) and mapper
/// `mapper` (`Min`, `Discrete`, points), translated.
fn mapped_lfo_program(lfo: &str, mapper: (&str, &str, &str), connections: &str) -> ir::Instrument {
    let (min, discrete, points) = mapper;
    let xml = format!(
        r#"<Program Gain="1">
      <Mappers><ControlSignalMapper Name="Mapper 1" Min="{min}" Max="1" Integer="0" Discrete="{discrete}">{points}</ControlSignalMapper></Mappers>
      <Modulators>
        <LFO Name="LFO 1" Bypass="0" SyncToHost="0" Freq="2" Phase="0" Bipolar="1" {lfo}/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>{connections}</Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap()
}

#[test]
fn a_mapped_lfo_routes_depth_never_scales_an_unmapped_route_of_the_same_lfo() {
    let out = mapped_lfo_program(
        r#"WaveFormType="0" Retrigger="1" Depth="0.5" DelayTime="0" RiseTime="0""#,
        ("0", "0", "0,0 1,0"),
        r#"<SignalConnection Ratio="1" Source="$Program/LFO 1" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
           <SignalConnection Ratio="1" Source="$Program/LFO 1" Destination="Pan" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>"#,
    );
    let g = &out.groups[0];
    let scaled: Vec<_> = (g.mods.iter())
        .filter_map(|m| match m.route.target {
            ir::ParamAddr::RouteIntensity { of } => Some(of),
            _ => None,
        })
        .collect();
    assert_eq!(scaled.len(), 1, "{:?}", g.mods);
    // The unmapped Pan route keeps its depth in its own amount and reads an
    // LFO copy no intensity scales.
    let pan = g
        .mods
        .iter()
        .find(|m| m.route.target == ir::ParamAddr::Pan)
        .expect("pan route");
    assert!(!scaled.contains(&pan.route.source), "{:?}", g.mods);
}

#[test]
fn a_discrete_mapper_on_an_lfo_holds_its_points() {
    for rise in ["0", "0.5"] {
        let out = mapped_lfo_program(
            &format!(r#"WaveFormType="0" Retrigger="1" Depth="1" DelayTime="0" RiseTime="{rise}""#),
            ("0", "1", "0,0 1,0 0,0"),
            r#"<SignalConnection Ratio="1" Source="$Program/LFO 1" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>"#,
        );
        let t = &out.groups[0].shapers[0];
        assert!(t.stepped, "rise {rise}: {t:?}");
    }
}

#[test]
fn a_steady_bipolar_mapped_lfo_on_gain_is_centred_like_a_rising_one() {
    for rise in ["0", "0.5"] {
        let out = mapped_lfo_program(
            &format!(r#"WaveFormType="0" Retrigger="1" Depth="1" DelayTime="0" RiseTime="{rise}""#),
            ("-1", "0", "-1,0 1,0"),
            r#"<SignalConnection Ratio="1" Source="$Program/LFO 1" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>"#,
        );
        assert_eq!(out.groups[0].shapers[0].table, [0.0, 1.0], "rise {rise}");
    }
}

#[test]
fn a_mapped_free_random_lfo_reads_the_copy_its_unmapped_routes_read() {
    let out = mapped_lfo_program(
        r#"Depth="1" DelayTime="0" RiseTime="0.5" WaveFormType="6" Retrigger="0""#,
        ("0", "0", "0,0 1,0"),
        r#"<SignalConnection Ratio="1" Source="$Program/LFO 1" Destination="Gain" Mapper="Mapper 1" ConnectionMode="0" Bypass="0" Inverted="0"/>
           <SignalConnection Ratio="1" Source="$Program/LFO 1" Destination="Pan" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>"#,
    );
    let g = &out.groups[0];
    assert_eq!(g.lfos.len(), 1, "{:?}", g.lfos);
}

#[test]
fn initially_bypassed_and_muted_elements_are_preserved_in_ir_and_script_tree() {
    let xml = r#"<Program Name="BypassedRuntime" Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[local _ = {"Bypass", "Mute", "Gain1", "Gain5"}]]></script></ScriptProcessor></Scripts>
      <Layers>
        <Layer Name="MutedLayer" Mute="1" BypassInsertFX="1" Gain="1">
          <Inserts>
            <Gain Name="LyrGain" Bypass="0" Volume="0.5"/>
          </Inserts>
          <BusRouters>
            <BusRouter Bypass="0" Gain="0.5" Destination="../../Aux0" PreFader="1"/>
            <BusRouter Bypass="1" Gain="0.75" Destination="../../Aux0" PreFader="1"/>
          </BusRouters>
          <Keygroups>
            <Keygroup Name="BypassedKg" Bypass="1" LowKey="0" HighKey="127">
              <Inserts>
                <OnePole Name="OP" Bypass="1" Freq="1200" Mode="0" KeyTracking="0"/>
                <MS20 Name="M20" Bypass="1" Freq="800" Q="0.4" Morph="0" KeyTracking="0"/>
                <XpanderFilter Name="XP" Bypass="1" Freq="1500" Q="0.2" Mode="3" Algorithm="0" DistortionType="0" KeyTracking="0"/>
              </Inserts>
              <Oscillators>
                <SamplePlayer Name="Osc0" Bypass="1" SamplePath="./a.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="1" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <DigitalEq Name="EQ6" Bypass="1" GainScale="1"
              Enabled1="1" Type1="6" Slope1="1" Freq1="100" Gain1="3"
              Enabled2="1" Type2="6" Slope2="1" Freq2="200" Gain2="2"
              Enabled3="1" Type3="6" Slope3="1" Freq3="400" Gain3="1"
              Enabled4="1" Type4="6" Slope4="1" Freq4="800" Gain4="-1"
              Enabled5="1" Type5="6" Slope5="1" Freq5="1600" Gain5="-2"
              Enabled6="1" Type6="6" Slope6="1" Freq6="3200" Gain6="4"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();

    // Layer and Keygroup are kept in IR (silenced at -200 dB, muted=false for script GroupVolume).
    assert_eq!(out.groups.len(), 1);
    let g = &out.groups[0];
    assert_eq!(g.volume_db, -200.0);
    assert!(!g.muted);

    // Bypassed SamplePlayer zone is preserved at exact-zero gain floor (-1000 dB -> 0.0f32).
    assert_eq!(g.zones.len(), 1);
    assert_eq!(g.zones[0].volume_db, -1000.0);
    assert_eq!(
        kontra_law::common::DB_GAIN.eval_unclamped(g.zones[0].volume_db),
        0.0
    );

    // All three initially bypassed keygroup filters are preserved with bypass=true.
    assert_eq!(g.inserts.len(), 3);
    for (slot, eff) in g.inserts.iter().enumerate() {
        let eff = eff.as_ref().expect("filter must be materialized");
        assert!(eff.bypass, "slot {slot} must be marked bypassed");
    }

    // Layer bus (1) has bypassed insert (from BypassInsertFX="1") and silenced fader.
    let layer_bus = &out.buses[1];
    assert_eq!(layer_bus.volume_db, -200.0);
    assert!(layer_bus.inserts[0].as_ref().unwrap().bypass);
    // Both active (0.5 -> -6.02 dB) and bypassed (-200 dB) BusRouters route through
    // dedicated intermediate send-fader buses (buses 2 & 3) into initially bypassed Aux0 (bus 4)
    // so `Program.layers[1].sends[1/2]:setParameter("Gain"|"Bypass", ...)` works live.
    assert_eq!(layer_bus.sends.len(), 2);
    assert_eq!(layer_bus.sends[0].bus, 2);
    assert_eq!(layer_bus.sends[0].level, 1.0);
    assert_eq!(layer_bus.sends[1].bus, 3);
    assert_eq!(layer_bus.sends[1].level, 1.0);
    assert!((out.buses[2].volume_db - (-6.0206)).abs() < 0.01);
    assert_eq!(out.buses[2].sends[0].bus, 4);
    assert!(out.buses[2].sends[0].post_fader);
    assert_eq!(out.buses[3].volume_db, -200.0);
    assert_eq!(out.buses[3].sends[0].bus, 4);

    // Bypassed AuxEffect bus (4) is silenced (-200 dB) and preserves ALL 6 DigitalEq bands (2 chunks), bypassed.
    let aux_bus = &out.buses[4];
    assert_eq!(aux_bus.volume_db, -200.0);
    assert_eq!(aux_bus.inserts.len(), 2);
    assert!(aux_bus.inserts.iter().all(|s| s.as_ref().unwrap().bypass));

    // Script tree binds group, bus (including BusRouters), fx (including keygroup filters), kind, and routed_knobs.
    let tree = std::str::from_utf8(
        &out.scripts[0]
            .data
            .iter()
            .find(|(k, _)| k == "__program.lua")
            .unwrap()
            .1,
    )
    .unwrap();
    assert!(tree.contains("group=0"), "missing group binding in {tree}");
    assert!(
        tree.contains("bus=1"),
        "missing layer bus binding in {tree}"
    );
    assert!(
        tree.contains("bus=2"),
        "missing BusRouter 1 send bus binding in {tree}"
    );
    assert!(tree.contains("bus=4"), "missing aux bus binding in {tree}");
    assert!(
        tree.contains(r#"kind="BusRouter""#),
        "missing BusRouter kind metadata in {tree}"
    );
    assert!(
        tree.contains("fx={0,0,0}"),
        "missing OnePole fx binding in {tree}"
    );
    assert!(
        tree.contains("fx={0,0,1}"),
        "missing MS20 fx binding in {tree}"
    );
    assert!(
        tree.contains("fx={0,0,2}"),
        "missing Xpander fx binding in {tree}"
    );
    assert!(
        tree.contains("routed_knobs={4,"),
        "missing DigitalEq routed_knobs in {tree}"
    );
}

#[test]
fn sample_start_playback_options_loops_and_crossfade_are_preserved() {
    let xml = r#"<Program Name="Playback">
      <Layers><Layer><Keygroups><Keygroup><Oscillators>
        <SamplePlayer Bypass="0" SampleStart="250" SamplePath="./plain.wav"/>
        <SamplePlayer Bypass="0" SamplePath="./plain.wav">
          <PlaybackOptions Start="100" Stop="900" PlayDirection="1" PlayRelease="0">
            <Loop Start="200" End="700" Type="1">
              <CrossFade Length="48"/>
            </Loop>
          </PlaybackOptions>
        </SamplePlayer>
        <SamplePlayer Bypass="0" SamplePath="./looped.wav">
          <PlaybackOptions Start="64"/>
        </SamplePlayer>
        <SamplePlayer Bypass="0" SamplePath="./plain.wav">
          <PlaybackOptions Start="120" LoopStart="80" LoopEnd="500" LoopMode="1" LinkLoopStart="1" CrossFade="16"/>
        </SamplePlayer>
      </Oscillators></Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let zones = &out.groups[0].zones;
    assert_eq!(zones.len(), 4);

    // 0: SampleStart carried directly (Stub samples have 1000 frames).
    assert_eq!(zones[0].start, 250);
    assert_eq!(zones[0].end, 1000);
    assert!(!zones[0].reverse);

    // 1: UVI Workstation <PlaybackOptions><Loop><CrossFade/> schema.
    assert_eq!(zones[1].start, 100);
    assert_eq!(zones[1].end, 900);
    assert!(zones[1].reverse);
    assert_eq!(zones[1].loops.len(), 1);
    let lp = zones[1].loops[0];
    assert_eq!((lp.start, lp.end, lp.crossfade), (200, 700, 48));
    assert!(lp.alternating);
    assert!(!lp.until_release);

    // 2: PlaybackOptions with only Start preserves embedded file loops.
    assert_eq!(zones[2].start, 64);
    assert_eq!(zones[2].loops.len(), 1);

    // 3: Flat LoopStart/LoopEnd/LoopMode/LinkLoopStart/CrossFade attributes.
    assert_eq!(zones[3].start, 120);
    assert_eq!(zones[3].loops.len(), 1);
    let lp3 = zones[3].loops[0];
    assert_eq!((lp3.start, lp3.end, lp3.crossfade), (120, 500, 16));
    assert!(!lp3.alternating);
    assert!(lp3.until_release);

    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("sample start") || d.feature.contains("playback options")),
        "unexpected diagnostics: {:?}",
        out.diagnostics
    );
}

#[test]
fn trigger_mode_exclusive_group_trigger_rule_and_latch_trigger_are_wired() {
    let xml = r#"<Program Name="Triggers">
      <Layers><Layer><Keygroups>
        <Keygroup Name="Rel" TriggerMode="1" ExclusiveGroup="2" TriggerRule="3" LatchTrigger="1">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
        <Keygroup Name="Choke" TriggerMode="0" ExclusiveGroup="2" TriggerRule="1">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(out.groups.len(), 2);

    let rel = &out.groups[0];
    assert_eq!(rel.trigger, ir::Trigger::Release);
    assert!(rel.one_shot && rel.repeat_cuts);
    assert_eq!(
        rel.start,
        vec![(ir::Join::And, ir::StartRule::Cycle { random: true })]
    );

    let choke = &out.groups[1];
    assert_eq!(choke.trigger, ir::Trigger::Attack);
    assert!(!choke.one_shot);
    assert_eq!(
        choke.start,
        vec![(ir::Join::And, ir::StartRule::Cycle { random: false })]
    );

    // Each ExclusiveGroup keygroup has its own VoiceGroup with exclusive=Some(2) so they choke each other.
    let vg0 = rel.voice_group.expect("exclusive voice group 0");
    let vg1 = choke.voice_group.expect("exclusive voice group 1");
    assert_ne!(vg0, vg1);
    assert_eq!(out.voice_groups[vg0].exclusive, Some(2));
    assert_eq!(out.voice_groups[vg1].exclusive, Some(2));

    assert!(
        !out.diagnostics.iter().any(|d| {
            matches!(
                d.feature.as_str(),
                "exclusive group" | "trigger rule" | "trigger mode" | "latch trigger"
            )
        }),
        "unexpected trigger diagnostics: {:?}",
        out.diagnostics
    );
}

#[test]
fn post_insert_aux_bypasses_program_inserts_while_pre_insert_aux_enters_them() {
    let xml = r#"<Program Name="PostInsertAux" Gain="1">
      <Inserts>
        <Gain Name="ProgGain" Bypass="0" Volume="2"/>
      </Inserts>
      <Layers>
        <Layer Name="L1" Gain="1">
          <BusRouters>
            <BusRouter Bypass="0" Gain="0.5" Destination="../../PreAux" PreFader="0"/>
            <BusRouter Bypass="0" Gain="0.25" Destination="../../PostAux" PreFader="0"/>
          </BusRouters>
          <Keygroups>
            <Keygroup><Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators></Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
      <Auxs>
        <AuxEffect Name="PreAux" Bypass="0" Gain="1" PreInsert="1">
          <Inserts><Gain Bypass="0" Volume="0.5"/></Inserts>
        </AuxEffect>
        <AuxEffect Name="PostAux" Bypass="0" Gain="1" PreInsert="0">
          <Inserts><Gain Bypass="0" Volume="0.75"/></Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();

    // Buses: 0=Main, 1=L1, 2=PreAux, 3=ProgramInserts, 4=PostAux.
    assert_eq!(out.buses.len(), 5);
    assert!(
        out.inserts.is_empty(),
        "program inserts moved to ProgramInserts bus"
    );

    let layer_bus = &out.buses[1];
    let pre_aux = &out.buses[2];
    let prog_bus = &out.buses[3];
    let post_aux = &out.buses[4];

    // Layer and PreAux feed ProgramInserts (not Main directly).
    assert!(!layer_bus.to_main);
    assert!(!pre_aux.to_main);
    assert!(layer_bus.sends.iter().any(|s| s.bus == 3 && s.post_fader));
    assert!(pre_aux.sends.iter().any(|s| s.bus == 3 && s.post_fader));
    assert!(layer_bus.sends.iter().any(|s| s.bus == 2 && s.level == 0.5));
    assert!(
        layer_bus
            .sends
            .iter()
            .any(|s| s.bus == 4 && s.level == 0.25)
    );

    // ProgramInserts bus runs the program's Gain(2.0) insert and goes to Main.
    assert!(prog_bus.to_main);
    assert!(matches!(
        prog_bus.inserts[0].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Gain(g)) if (*g - 2.0).abs() < 1e-6
    ));

    // PostAux goes directly to Main, bypassing ProgramInserts.
    assert!(post_aux.to_main);
    assert!(!post_aux.sends.iter().any(|s| s.bus == 3));

    // Zero validation errors and zero "aux after the program's inserts" diagnostics.
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("aux after") || d.impact == ir::Impact::Broken),
        "unexpected diagnostics: {:?}",
        out.diagnostics
    );
}

#[test]
fn non_sample_oscillators_and_unknown_broken_diagnostic_translate_cleanly() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="36" HighKey="47">
          <Oscillators><MinBlepGenerator Bypass="0" Waveform="3" StartPhase="0.25"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="48" HighKey="59">
          <Oscillators><MinBlepGeneratorStack Bypass="0" Waveform1="1" Gain1="1" Waveform2="1" Gain2="1" FineTune2="12" Waveform3="1" Gain3="1" FineTune3="-12"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="60" HighKey="60">
          <Oscillators><NoiseOscillator Bypass="0"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="61" HighKey="61">
          <Oscillators><TimeAndPitchOscillator Bypass="0" SamplePath="./a.wav" Speed="1.5"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="62" HighKey="62">
          <Oscillators><GranularOscillator Bypass="0" SamplePath="./a.wav" GrainSize="0.05" Density="12" Position="0.3"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="63" HighKey="63">
          <Oscillators><WaveTableOscillator Bypass="0" SamplePath="./a.wav" WaveIndex="0.6"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="64" HighKey="64">
          <Oscillators><Organ Bypass="0" DrawbarGain0="1.0" DrawbarGain2="1.0" DrawbarGain4="0.0"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="65" HighKey="65">
          <Oscillators><BassDrumOscillator Bypass="0"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="66" HighKey="66">
          <Oscillators><PluckOscillator Bypass="0"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(ir::validate(&out).is_empty(), "{:?}", ir::validate(&out));
    assert!(matches!(
        out.groups[0].generator,
        Some(ir::Generator::Oscillator { wave: ir::Wave::Triangle, phase, .. }) if (phase - 0.25).abs() < 1e-6
    ));
    // MinBlepGeneratorStack with 3 same-wave voices stays in ONE group with 3 detuned zones.
    assert!(matches!(
        out.groups[1].generator,
        Some(ir::Generator::Oscillator {
            wave: ir::Wave::Saw,
            ..
        })
    ));
    assert_eq!(out.groups[1].zones.len(), 3);
    // NoiseOscillator.
    assert!(matches!(
        out.groups[2].generator,
        Some(ir::Generator::Oscillator {
            wave: ir::Wave::Random,
            ..
        })
    ));
    // TimeAndPitchOscillator sets group.speed.
    assert_eq!(out.groups[3].speed, Some(1.5));
    // GranularOscillator.
    assert!(matches!(
        out.groups[4].generator,
        Some(ir::Generator::Granular { grain_ms, density, .. }) if (grain_ms - 50.0).abs() < 1e-3 && (density - 12.0).abs() < 1e-3
    ));
    // WaveTableOscillator with sample path -> Generator::Wavetable.
    assert!(matches!(
        out.groups[5].generator,
        Some(ir::Generator::Wavetable(wt)) if (wt.position - 0.6).abs() < 1e-5
    ));
    // Organ with 2 active drawbars stays in ONE harmonic group with 2 drawbar zones (no 9-group clone!).
    assert!(matches!(
        out.groups[6].generator,
        Some(ir::Generator::Oscillator {
            wave: ir::Wave::Sine,
            ..
        })
    ));
    assert_eq!(out.groups[6].zones.len(), 2);
    // BassDrumOscillator attaches pitch envelope.
    assert!(!out.groups[7].envelopes.is_empty());
    // PluckOscillator now translates natively into Generator::PluckedString (zero Impact::Broken).
    assert!(matches!(
        out.groups[8].generator,
        Some(ir::Generator::PluckedString { .. })
    ));
    assert!(!out.diagnostics.iter().any(|d| {
        d.impact == ir::Impact::Broken
            && d.feature == "unsupported oscillator"
            && d.detail.contains("PluckOscillator")
    }));
}

#[test]
fn event_processors_microtuner_arpeggiator_midi_player_and_midi_out_translate() {
    struct DataStub(Vec<(String, Option<Vec<u8>>)>);
    impl Library for DataStub {
        fn sample(&self, program_dir: &str, reference: &str) -> Result<Sampled, String> {
            Stub.sample(program_dir, reference)
        }
        fn modules(&self) -> Vec<(String, Vec<u8>)> {
            Vec::new()
        }
        fn processor_file(&self, _dir: &str, path: &str) -> Option<Vec<u8>> {
            self.0
                .iter()
                .find_map(|(p, bytes)| (p == path).then(|| bytes.clone()).flatten())
        }
    }
    // Minimal Type-0 MIDI file: MThd (ppqn=480), MTrk with NoteOn(64,100) @0, NoteOff @240.
    let mid: Vec<u8> = vec![
        b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xe0, b'M', b'T', b'r', b'k', 0, 0,
        0, 13, 0x00, 0x90, 64, 100, 0x81, 0x70, 0x80, 64, 0, 0x00, 0xff, 0x2f, 0x00,
    ];
    let scl = b"! Custom 12\nJust test\n 12\n 100.0\n 200.0\n 350.0\n 400.0\n 500.0\n 600.0\n 700.0\n 800.0\n 900.0\n 1000.0\n 1100.0\n 2/1\n".to_vec();
    let lib = DataStub(vec![
        ("tuning/test.scl".into(), Some(scl)),
        ("midi/pat.mid".into(), Some(mid)),
    ]);
    let xml = r#"<Program Gain="1">
      <EventProcessors>
        <MicroTuner Name="MT" Bypass="0" Path="tuning/test.scl"/>
        <Arpeggiator Name="Arp" Bypass="0" Mode="0" Resolution="0.25" StepLength="0.75" Octave="1" Hold="1"/>
        <ScriptProcessor Name="UserScript" Bypass="0"><script><![CDATA[function onNote(e) end]]></script></ScriptProcessor>
        <MidiPlayer Name="Player" Bypass="0" Path="midi/pat.mid" AutoPlay="1" Loop="1" Transpose="0"/>
        <MidiOut Name="Out" Bypass="0" MidiChannel="3"/>
      </EventProcessors>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="60" HighKey="63">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &lib, &|_| Vec::new()).unwrap();
    assert!(ir::validate(&out).is_empty(), "{:?}", ir::validate(&out));
    // MicroTuner splits 60..=63 because degree 3 (key 63) is 350 cents (+0.50 semitones).
    let k63 = out.groups[0]
        .zones
        .iter()
        .find(|z| *z.keys.start() == 63)
        .expect("key 63 zone");
    assert!((k63.tune - 0.5).abs() < 1e-4, "tune={}", k63.tune);
    // Exact XML declaration order preserved: Arp -> UserScript -> MidiPlayer -> MidiOut!
    assert_eq!(out.scripts.len(), 4);
    assert!(out.scripts[0].source.contains("run_arp"));
    assert!(
        out.scripts[0]
            .source
            .contains("HOLD, NUM_STEPS = 1, 0, true")
    );
    assert_eq!(out.scripts[1].name, "UserScript");
    assert!(out.scripts[2].source.contains("{0,64,100,0.5}"));
    assert!(out.scripts[3].source.contains("channel = 3"));
    assert!(out.scripts[3].source.contains("Event.NoteOff"));
}

#[test]
fn feedback_machine_per_voice_fx_connection_mode_modulators_and_extra_fx_work() {
    let xml = r#"<Program Gain="1">
      <ControlSignalSources>
        <ConstantModulation Name="Macro 1" Value="0.25"/>
      </ControlSignalSources>
      <Modulators>
        <AnalogADSR Name="Env1" Bypass="0" AttackTime="0.02" DecayTime="0.2" SustainLevel="0.5" ReleaseTime="0.3"/>
        <Drunk Name="Drunk1" Bypass="0" Rate="3" Step="0.6"/>
        <ParametricLFO Name="ParamLfo" Bypass="0" Freq="4" Shape="1" Depth="0.5"/>
        <VoiceModulator Name="VoiceMod" Bypass="0"/>
      </Modulators>
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        function onInit() end
      ]]></script></ScriptProcessor></Scripts>
      <Inserts>
        <FeedbackMachine Name="FB" Bypass="0" DelayTime="0.125" Feedback="0.45" Mix="0.6"/>
        <Chorus Name="Ch" Bypass="0" Speed="0.8" Depth="0.5" Mix="0.4"/>
        <SimpleDelay Name="SD" Bypass="0" DelayTime="0.25" Feedback="0.35" Mix="0.5"/>
        <Rotary Name="Rot" Bypass="0" SpeedMode="1"/>
        <AutoWah Name="Wah" Bypass="0" Q="3" Sensitivity="0.7" Gain="1.0"/>
      </Inserts>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="0.8" Source="$Program/Env1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="0.5" Source="$Program/Drunk1" Destination="Pan" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="0.4" Source="$Program/ParamLfo" Destination="Pan" ConnectionMode="0" Bypass="0" Inverted="0"/>
            <SignalConnection Ratio="0.2" Source="$Program/VoiceMod" Destination="Pan" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Inserts>
            <Drive Bypass="0" DriveAmount="0.4" Mode="0"/>
            <XpanderFilter Name="XF" Bypass="0" Freq="1200" Q="0.6" Mode="3" Algorithm="1" DistortionType="1">
              <Connections>
                <SignalConnection Ratio="0.5" Source="$Program/Macro 1" Destination="Freq" ConnectionMode="1" Bypass="0" Inverted="0"/>
              </Connections>
            </XpanderFilter>
          </Inserts>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(ir::validate(&out).is_empty(), "{:?}", ir::validate(&out));

    // FeedbackMachine DelayTime="0.125" (seconds) -> 125.0 ms with 0.45 feedback.
    let all_fx: Vec<_> = out
        .inserts
        .iter()
        .chain(out.buses.iter().flat_map(|b| b.inserts.iter()))
        .flatten()
        .collect();
    assert!(all_fx.iter().any(|e| matches!(
        &e.kind,
        ir::EffectKind::Delay(d) if d.time == ir::DelayTime::Ms(125.0) && (d.feedback[0][0] - 0.45).abs() < 1e-6
    )));

    // Top extra FX (Chorus, SimpleDelay, Rotary, AutoWah) built cleanly.
    assert!(
        all_fx
            .iter()
            .any(|e| matches!(e.kind, ir::EffectKind::Ensemble(_)))
    );
    assert!(
        all_fx
            .iter()
            .any(|e| matches!(e.kind, ir::EffectKind::Delay(_)))
    );
    assert!(
        all_fx
            .iter()
            .any(|e| matches!(e.kind, ir::EffectKind::Rotary(_)))
    );
    assert!(
        all_fx
            .iter()
            .any(|e| matches!(e.kind, ir::EffectKind::AutoWah(_)))
    );

    // PER_VOICE carries Drive + XpanderFilter (even with DistortionType=1), and AnalogADSR + Macro ConnectionMode=1 + Drunk + ParametricLFO are wired. Voice indexing is reported separately.
    let g = &out.groups[0];
    assert!(matches!(
        g.inserts[0].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Shaper(_))
    ));
    assert!(matches!(
        g.inserts[1].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Filter(_))
    ));
    assert!((g.envelope.depth - 0.8).abs() < 1e-6);
    assert!((g.envelope.floor - 0.2).abs() < 1e-6);
    assert!(g.mods.iter().any(
        |m| m.route.target == ir::ParamAddr::FilterCutoff { insert: 1 }
            && matches!(m.route.source, ir::Source::Shaped(_))
    ));
    assert!(
        !g.mods
            .iter()
            .any(|m| m.route.source == ir::Source::Random { bipolar: false })
    );
    assert!(g.mods.iter().any(|m| {
        m.route.source
            == ir::Source::VoiceStep {
                steps: 8,
                legato: false,
            }
    }));
}

#[test]
fn keygroup_placement_gain_matrix_handles_six_channels_without_double_apply_or_diag() {
    // VWinds-style 6-channel bundle mixed by the keygroup's GainMatrix.
    let xml = r#"<Program Gain="1">
      <Layers>
        <Layer Gain="1" Pan="0">
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Inserts>
                <GainMatrix Bypass="0"
                  Gain_1_1="1" Gain_1_2="0.002" Gain_2_1="1" Gain_2_2="0"
                  Gain_3_1="0.9" Gain_4_1="0.8" Gain_5_1="0.7" Gain_6_1="0.6"
                  Gain_7_7="1" Gain_8_8="1"/>
                <Gain Bypass="0" Volume="0.5"/>
              </Inserts>
              <Oscillators>
                <SamplePlayer Bypass="0" SamplePath="./v/*c1.wav*c2.wav*c3.wav*c4.wav*c5.wav*c6.wav"/>
              </Oscillators>
            </Keygroup>
            <Keygroup LowKey="60" HighKey="60">
              <Inserts>
                <GainMatrix Bypass="0" Gain_1_1="0.5" Gain_2_1="0.25" Gain_1_2="0.1" Gain_2_2="0.8"/>
              </Inserts>
              <Oscillators>
                <MinBlepGenerator Bypass="0" Waveform="0" BaseNote="60"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
      <Auxs>
        <AuxEffect Name="AuxBypass" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <GainMatrix Bypass="1" Gain_1_1="1" Gain_3_1="0.5"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    // Placement GainMatrix mixes all 6 channels into zone.mix and is NOT duplicated
    // in group.inserts[0] (slot 1 still holds the following Gain insert).
    let placed = &out.groups[0];
    assert_eq!(placed.zones.len(), 6);
    assert_eq!(placed.zones[0].mix, vec![[1.0, 0.002]]);
    assert_eq!(placed.zones[2].mix, vec![[0.9, 0.0]]);
    assert_eq!(placed.zones[5].mix, vec![[0.6, 0.0]]);
    assert!(placed.inserts[0].is_none());
    assert!(matches!(
        placed.inserts[1].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Gain(g)) if (*g - 0.5).abs() < 1e-6
    ));
    // Synth-only keygroup without sample placement still runs its 2×2 GainMatrix insert.
    let synth = &out.groups[1];
    assert_eq!(
        synth.inserts[0].as_ref().map(|e| &e.kind),
        Some(&ir::EffectKind::Matrix([[0.5, 0.25], [0.1, 0.8]]))
    );
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("GainMatrix")),
        "unexpected GainMatrix diagnostic: {:?}",
        out.diagnostics
    );
}

#[test]
fn digital_eq_q_attributes_translate_and_stay_parity_exact_with_knob_model() {
    let xml = r#"<Program Gain="1">
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <DigitalEq Bypass="0" GainScale="1"
              Enabled1="1" Type1="6" Slope1="0" Freq1="1108" Gain1="-6" Bandwidth1="0.4" Q1="0.70710677"
              Enabled2="1" Type2="1" Slope2="1" Freq2="80" Gain2="0" Bandwidth2="1" Q2="0.26419705"
              Enabled3="1" Type3="5" Slope3="1" Freq3="13300" Gain3="-6.5" Bandwidth3="1.75" Q3="0.61801112"
              Enabled4="1" Type4="6" Slope4="0" Freq4="2000" Gain4="3" Q4="2.5"
              Enabled16="0" Type16="5" Slope16="1" Freq16="16000" Gain16="0" Q16="0.70710677"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("DigitalEq")),
        "unexpected DigitalEq diagnostic: {:?}",
        out.diagnostics
    );
    let aux = out.buses.last().unwrap();
    let Some(ir::EffectKind::Eq(bells)) = aux.inserts[0].as_ref().map(|e| e.kind.clone()) else {
        panic!("{:?}", aux.inserts);
    };
    // Band 1: Peak with Bandwidth1=0.4 takes Bandwidth law.
    assert!((bells[0].q - 3.596).abs() < 1e-2, "{}", bells[0].q);
    // Band 2: HighPass uses Q2 directly.
    assert!((bells[1].q - 0.264_197_05).abs() < 1e-5, "{}", bells[1].q);
    // Band 3: HighShelf maps Q3 via RBJ slope S = 2·Q².
    let q3 = 0.618_011_1_f32;
    let expected_s = 2.0 * q3 * q3;
    assert!((bells[2].q - expected_s).abs() < 1e-5, "{}", bells[2].q);
    // Band 4: Peak without Bandwidth4 uses Q4 directly.
    assert!((bells[3].q - 2.5).abs() < 1e-4, "{}", bells[3].q);

    // KnobModel decode + build_effect matches loaded EQ bit-for-bit (within f32 ulps)
    // and exposes live Q knobs on non-Peak bands.
    let eq_node = doc
        .descendants()
        .find(|n| n.has_tag_name("DigitalEq"))
        .unwrap();
    let (km, map) = models::decode_model(eq_node, 0, false).unwrap();
    let built = km
        .build_effect(
            &km.saved,
            &ir::Effect {
                kind: ir::EffectKind::Other,
                bypass: false,
                output: 1.0,
                dry: 0.0,
            },
        )
        .unwrap();
    let ir::EffectKind::Eq(model_bells) = built.kind else {
        panic!("{built:?}");
    };
    for (a, b) in bells.iter().zip(model_bells.iter()) {
        assert_eq!(a.shape, b.shape);
        assert!((a.hz - b.hz).abs() < 1e-4);
        assert!((a.gain_db - b.gain_db).abs() < 1e-4);
        assert!((a.q - b.q).abs() < 1e-4, "load {} vs model {}", a.q, b.q);
    }
    assert!(map.iter().any(|(name, _)| name == "Q2"));
    assert!(map.iter().any(|(name, _)| name == "Q3"));
}

#[test]
fn digital_eq_carries_overall_gain_transpose_bandpass_and_notch_with_knob_model_parity() {
    let xml = r#"<Program Gain="1">
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <DigitalEq Bypass="0" GainScale="1" OverallGain="6" Transpose="12"
              Enabled1="1" Type1="2" Slope1="1" Freq1="500" Q1="1.2"
              Enabled2="1" Type2="3" Slope2="1" Freq2="1000" Q2="4.0"
              Enabled3="1" Type3="6" Slope3="1" Freq3="2000" Gain3="3" Bandwidth3="1"
              Enabled4="1" Type4="5" Slope4="1" Freq4="4000" Gain4="-2" Q4="0.70710677"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("DigitalEq")),
        "unexpected DigitalEq diagnostic: {:?}",
        out.diagnostics
    );
    let aux = out.buses.last().unwrap();
    // 5 bells total (BandPass=2 + Notch=1 + Peak=1 + HighShelf=1) -> 2 chained 4-band Eq slots.
    assert_eq!(aux.inserts.len(), 2);
    let fx0 = aux.inserts[0].as_ref().unwrap();
    let fx1 = aux.inserts[1].as_ref().unwrap();
    // OverallGain (+6 dB) applies ONCE on chunk 0, never doubled on chunk 1.
    assert!(
        (fx0.output - 10f32.powf(6.0 / 20.0)).abs() < 1e-4,
        "{}",
        fx0.output
    );
    assert!((fx1.output - 1.0).abs() < 1e-6, "{}", fx1.output);

    let ir::EffectKind::Eq(b0) = fx0.kind else {
        panic!("{fx0:?}");
    };
    let ir::EffectKind::Eq(b1) = fx1.kind else {
        panic!("{fx1:?}");
    };
    // Transpose=+12 doubles every frequency; Type 2 = BandPass (HP + LP); Type 3 = Notch (-36 dB Peak).
    assert_eq!(b0[0].shape, ir::Shape::HighPass);
    assert!((b0[0].hz - 1000.0).abs() < 1e-3);
    assert_eq!(b0[1].shape, ir::Shape::LowPass);
    assert!((b0[1].hz - 1000.0).abs() < 1e-3);
    assert_eq!(b0[2].shape, ir::Shape::Peak);
    assert!((b0[2].hz - 2000.0).abs() < 1e-3);
    assert!((b0[2].gain_db - (-36.0)).abs() < 1e-4);
    assert!((b0[2].q - 4.0).abs() < 1e-4);
    assert_eq!(b0[3].shape, ir::Shape::Peak);
    assert!((b0[3].hz - 4000.0).abs() < 1e-3);
    assert_eq!(b1[0].shape, ir::Shape::HighShelf);
    assert!((b1[0].hz - 8000.0).abs() < 1e-3);

    // KnobModel decode + build_effect matches both chunks bit-for-bit and exposes OverallGain/Transpose.
    let eq_node = doc
        .descendants()
        .find(|n| n.has_tag_name("DigitalEq"))
        .unwrap();
    let stub_fx = ir::Effect {
        kind: ir::EffectKind::Other,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    for (chunk, expected) in [(0, fx0), (1, fx1)] {
        let (km, map) = models::decode_model(eq_node, chunk, false).unwrap();
        let built = km.build_effect(&km.saved, &stub_fx).unwrap();
        assert!((built.output - expected.output).abs() < 1e-4);
        assert_eq!(built.kind, expected.kind);
        assert!(map.iter().any(|(n, _)| n == "Transpose"));
        assert_eq!(map.iter().any(|(n, _)| n == "OverallGain"), chunk == 0);
    }
}

#[test]
fn sparkverb_mode_and_dual_delay_corpus_attrs_emit_zero_ignored_diagnostics() {
    let xml = r#"<Program Gain="1">
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <SparkVerb Bypass="0" ModDepth="5.9121876" ModRate="1" Diffusion="0.61799997"
              DiffusionStart="10" Width="1" RoomSize="20" DecayTime="2.2388823"
              DecayLow="0.16929972" DecayHigh="0.70764023" FreqLow="250" FreqHigh="12000"
              Shape="0" Mix="1" Quality="3" Mode="1" HiCut="1" LowCut="0" Rolloff="20000"
              DiffusionOnOff="1" PreDelay="0" MixMode="1" SparkVerbVersion="1"/>
            <DualDelay Bypass="0" SyncToHost="1" DelayTime="0.5" LowCut="27.361252" HighCut="2630"
              PeakFreq="1000" PeakGain="0" PeakQ="1" Feedback="0.41065004" Mix="1" Rotation="90"
              InputWidth="1" OutputWidth="1" DelayRatio="0" FeedbackRatio="0" InputRotation="1"
              OutputRotation="0" ModDepth="0" ModRate="1" ModChannelOffset="1" Interpolation="1"
              DualDelayVersion="1"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(
        out.diagnostics.is_empty(),
        "expected zero diagnostics, got {:?}",
        out.diagnostics
    );
}

#[test]
fn layer_num_voices_per_note_default_is_clean_and_unison_reports_audible() {
    let xml = r#"<Program Gain="1">
      <Layers>
        <Layer Name="Layer 0" Gain="1" Pan="0" CustomPolyphony="0" PlayMode="0" NumVoicesPerNote="1">
          <Keygroups><Keygroup><Oscillators><SamplePlayer SamplePath="./a.wav"/></Oscillators></Keygroup></Keygroups>
        </Layer>
        <Layer Name="Layer 1" Gain="1" Pan="0" CustomPolyphony="0" PlayMode="0" NumVoicesPerNote="4">
          <Keygroups><Keygroup><Oscillators><SamplePlayer SamplePath="./b.wav"/></Oscillators></Keygroup></Keygroups>
        </Layer>
      </Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    // Default NumVoicesPerNote="1" is a single normal voice (not a per-key choke).
    assert_eq!(out.groups[0].voice_group, None);
    assert!(out.voice_groups.is_empty());
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature == "ignored Layer.NumVoicesPerNote"),
        "{:?}",
        out.diagnostics
    );
    let unison: Vec<_> = out
        .diagnostics
        .iter()
        .filter(|d| d.feature == "unmodelled Layer.NumVoicesPerNote")
        .collect();
    assert_eq!(unison.len(), 1, "{:?}", out.diagnostics);
    assert_eq!(unison[0].impact, ir::Impact::Audible);
    assert!(unison[0].detail.contains('4'), "{:?}", unison[0]);
}

#[test]
fn step_envelope_levels_and_depth_translate_with_zero_ignored_diagnostics() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <StepEnvelope Name="Step Envelope 1" Bypass="0" SyncToHost="1" NumSteps="4" Freq="0.25"
          Retrigger="0" Bipolar="0" InterpolationMode="0" Smooth="0" Depth="0.5"
          Levels="0,000000 1,000000 0,500000 0,250000"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0" NumVoicesPerNote="1"><Keygroups><Keygroup LowKey="0" HighKey="127">
        <Oscillators>
          <SamplePlayer Bypass="0" SamplePath="./a.wav">
            <Connections>
              <SignalConnection Ratio="12" Source="$Program/Step Envelope 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
            </Connections>
          </SamplePlayer>
        </Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(
        out.diagnostics.is_empty(),
        "expected zero diagnostics, got {:?}",
        out.diagnostics
    );
    let shaper = &out.groups[0].shapers[0];
    for (p, level) in [(0.125, 0.0), (0.375, 0.5), (0.625, 0.25), (0.875, 0.125)] {
        let x = 1.0 - 2.0 * p;
        assert!((shaper.apply((x + 1.0) / 2.0) - level).abs() < 1e-6, "{p}");
    }
}

#[test]
fn layer_glide_note_polyphony_and_velocity_curve_wire_into_ir() {
    let xml = r#"<Program Gain="1">
      <Layers>
        <Layer Gain="1" Pan="0" GlideMode="3" GlideTime="0.25" NotePolyphony="2" VelocityCurve="1">
          <Keygroups><Keygroup LowKey="0" HighKey="127">
            <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
          </Keygroup></Keygroups>
        </Layer>
      </Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

    let g = &out.groups[0];
    let glide = g.glide.expect("GlideMode=3 enables legato glide");
    assert_eq!(glide.depth, 1.0);
    assert!((glide.seconds - 0.25).abs() < 1e-6);
    assert!(glide.legato);

    let vg_idx = g.voice_group.expect("voice group allocated");
    let vg = &out.voice_groups[vg_idx];
    assert_eq!(vg.voices, 1);
    assert_eq!(vg.per_key, Some(2));

    let shaper = g
        .shapers
        .iter()
        .find(|s| s.source == ir::Source::Velocity)
        .expect("VelocityCurve shaper");
    // VelocityCurve=1 => exponent 2^1 = 2 => mid velocity ~ 0.25
    assert!(
        (shaper.apply(0.5) - 0.25).abs() < 0.02,
        "{}",
        shaper.apply(0.5)
    );
    assert!(g.mods.iter().any(|m| {
        matches!(m.route.source, ir::Source::Shaped(_)) && m.route.target == ir::ParamAddr::Volume
    }));
}

#[test]
fn keygroup_fade_release_trigger_and_trigger_sync_wire_correctly() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="60" FadeIn="0.15" FadeOut="0.4" ReleaseTrigger="1" TriggerSync="0">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="61" HighKey="127" TriggerSync="2">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./b.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();

    let g0 = &out.groups[0];
    assert_eq!(g0.trigger, ir::Trigger::Release);
    assert!((g0.envelope.attack - 0.15).abs() < 1e-6);
    assert!((g0.envelope.release - 0.4).abs() < 1e-6);

    assert_eq!(out.groups[1].trigger, ir::Trigger::Attack);
    assert_eq!(out.diagnostics.len(), 1, "{:?}", out.diagnostics);
    assert_eq!(
        out.diagnostics[0].feature,
        "unmodelled Keygroup.TriggerSync"
    );
    assert_eq!(out.diagnostics[0].impact, ir::Impact::Audible);
}

#[test]
fn sample_player_end_use_loop_and_loop_crossfade_wire_correctly() {
    let xml = r#"<Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="60">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./looped.wav" SampleEnd="800" UseLoop="0"/></Oscillators>
        </Keygroup>
        <Keygroup LowKey="61" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./looped.wav" UseLoop="1" LoopCrossfade="128"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

    let z0 = &out.groups[0].zones[0];
    assert_eq!(z0.end, 800);
    assert!(z0.loops.is_empty(), "UseLoop=0 must disable file loop");

    let z1 = &out.groups[1].zones[0];
    assert_eq!(z1.loops.len(), 1);
    assert_eq!(z1.loops[0].crossfade, 128);
}

#[test]
fn analog_adsr_punch_and_key_vel_time_scaling_wire_correctly() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <AnalogADSR Name="Amp. Env" AttackTime="0.1" DecayTime="0.5" SustainLevel="0.7"
          ReleaseTime="0.2" Punch="0.5" KeyToAttack="0.4" KeyToDecay="-0.6"
          VelToAttack="0.8" VelToDecay="0.3"/>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="$Program/Amp. Env" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

    let g = &out.groups[0];
    assert!((g.envelope.attack_shape - (-2.0)).abs() < 1e-6);
    assert!((g.envelope.decay_shape - (-2.0)).abs() < 1e-6);

    let find_stage = |src: ir::Source, stage: ir::EnvStage| {
        g.mods
            .iter()
            .find(|m| {
                m.route.source == src
                    && m.route.target
                        == ir::ParamAddr::EnvelopeStage {
                            envelope: None,
                            stage,
                        }
            })
            .map(|m| m.route.depth)
    };
    assert!((find_stage(ir::Source::Key, ir::EnvStage::Attack).unwrap() - (-0.2)).abs() < 1e-6);
    assert!((find_stage(ir::Source::Key, ir::EnvStage::Decay).unwrap() - 0.3).abs() < 1e-6);
    assert!(
        (find_stage(ir::Source::Velocity, ir::EnvStage::Attack).unwrap() - (-0.8)).abs() < 1e-6
    );
    assert!((find_stage(ir::Source::Velocity, ir::EnvStage::Decay).unwrap() - (-0.3)).abs() < 1e-6);
}

#[test]
fn user_table_is_known_and_unread_attrs_are_no_longer_silently_suppressed() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <LFO Name="LFO 1" Freq="1" WaveFormType="0">
          <UserTable Data="0 0.5 1"/>
        </LFO>
      </Modulators>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators>
            <SamplePlayer Bypass="0" SamplePath="./a.wav">
              <Connections>
                <SignalConnection Ratio="1" Offset="0.25" Source="$Program/LFO 1" Destination="Pitch" Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/>
              </Connections>
            </SamplePlayer>
          </Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature == "ignored element UserTable"),
        "UserTable should be recognized, got {:?}",
        out.diagnostics
    );
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.feature == "ignored SignalConnection.Offset"),
        "unread SignalConnection.Offset must no longer be suppressed, got {:?}",
        out.diagnostics
    );
}

#[test]
fn w11_sampled_reverb_live_damping_width_and_convolver_normalize_power() {
    let xml = r#"<Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local rev = Program.auxEffects[1].inserts[1]
        rev:setParameter("Wet", 0.8)
        rev:setParameter("DampingLow", 0.5)
        rev:setParameter("DampingHigh", 0.8)
        rev:setParameter("Width", 0.75)
        local conv = Program.auxEffects[2].inserts[1]
        conv:setParameter("NormalizePower", 1)
      ]]></script></ScriptProcessor></Scripts>
      <Auxs>
        <AuxEffect Name="VerbAux" Bypass="0" Gain="1" Pan="0">
          <Inserts>
            <SampledReverb SamplePath="./hall.wav" Wet="0.6" Dry="0" NormalizePower="1"
              DampingLow="0.0" DampingHigh="0.0" Width="0.0"/>
          </Inserts>
        </AuxEffect>
        <AuxEffect Name="ConvAux" Bypass="0" Gain="1" Pan="0">
          <Inserts>
            <Convolver SamplePath="./ir.wav" Wet="0.8" Dry="0.2" NormalizePower="0"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!(ir::validate(&out).is_empty(), "{:?}", ir::validate(&out));

    // VerbAux emits [Convolution, Eq(damp), Matrix(width)] with live KnobModels on all 3.
    let verb_bus_idx = out
        .buses
        .iter()
        .position(|b| b.name == "VerbAux")
        .expect("VerbAux bus");
    let verb_bus = &out.buses[verb_bus_idx];
    assert_eq!(verb_bus.inserts.len(), 3);
    assert!(matches!(
        verb_bus.inserts[0].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Convolution { .. })
    ));
    assert!(matches!(
        verb_bus.inserts[1].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Eq(_))
    ));
    assert!(matches!(
        verb_bus.inserts[2].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Matrix(_))
    ));
    // Companion slots carry live damping & width, so the impulse does not double-apply cuts/mix.
    assert_eq!(out.impulses[0].cuts, None);
    assert_eq!(out.impulses[0].mix, None);

    // Live DampingLow / DampingHigh knob updates change Eq bands from FLAT to HighPass / LowPass.
    let damp_km = out
        .slot_models
        .iter()
        .find(|(at, slot, _)| *at == ir::RackAt::Bus((verb_bus_idx - 1) as u8) && *slot == 1)
        .map(|(_, _, km)| km)
        .expect("SampledReverb damping KnobModel");
    let damp_cur = verb_bus.inserts[1].as_ref().unwrap();
    let damp_moved = ir::eval_model_effect(damp_km.id, &[0.5, 0.8], damp_cur).unwrap();
    let ir::EffectKind::Eq(bells) = damp_moved.kind else {
        panic!("expected Eq, got {:?}", damp_moved.kind);
    };
    assert_eq!(bells[0].shape, ir::Shape::HighPass);
    assert!((bells[0].hz - 200.0).abs() < 1e-2, "lo hz={}", bells[0].hz);
    assert_eq!(bells[1].shape, ir::Shape::LowPass);
    let expected_hi = 20_000.0 * 0.025_f32.powf(0.8);
    assert!(
        (bells[1].hz - expected_hi).abs() < 1.0,
        "hi hz={} vs {expected_hi}",
        bells[1].hz
    );

    // Live Width knob updates change Matrix from identity to widened / mono-collapsed stereo.
    let width_km = out
        .slot_models
        .iter()
        .find(|(at, slot, _)| *at == ir::RackAt::Bus((verb_bus_idx - 1) as u8) && *slot == 2)
        .map(|(_, _, km)| km)
        .expect("SampledReverb width KnobModel");
    let width_cur = verb_bus.inserts[2].as_ref().unwrap();
    let width_wide = ir::eval_model_effect(width_km.id, &[0.75], width_cur).unwrap();
    let width_mono = ir::eval_model_effect(width_km.id, &[-1.0], width_cur).unwrap();
    assert_ne!(width_wide.kind, width_cur.kind);
    assert_ne!(width_mono.kind, width_wide.kind);

    // Live Convolver.NormalizePower toggle compensates output gain relative to load state.
    let conv_bus_idx = out
        .buses
        .iter()
        .position(|b| b.name == "ConvAux")
        .expect("ConvAux bus");
    let conv_km = out
        .slot_models
        .iter()
        .find(|(at, slot, _)| *at == ir::RackAt::Bus((conv_bus_idx - 1) as u8) && *slot == 0)
        .map(|(_, _, km)| km)
        .expect("Convolver KnobModel");
    let conv_cur = out.buses[conv_bus_idx].inserts[0].as_ref().unwrap();
    let mut params = conv_km.saved.to_vec();
    let at_load = ir::eval_model_effect(conv_km.id, &params, conv_cur).unwrap();
    assert!((at_load.output - 0.8).abs() < 1e-6);
    params[2] = 1.0; // NormalizePower: 0 -> 1
    let normalized_live = ir::eval_model_effect(conv_km.id, &params, conv_cur).unwrap();
    assert!(
        (normalized_live.output - 0.8 * models::RAW_WET).abs() < 1e-6,
        "expected NormalizePower 0->1 to scale wet by RAW_WET, got {}",
        normalized_live.output
    );
}

#[test]
fn w11_sample_player_sample_start_millisecond_offsets_zone_start() {
    struct LongStub;
    impl Library for LongStub {
        fn sample(&self, _: &str, reference: &str) -> Result<Sampled, String> {
            Ok(Sampled {
                sample: ir::Sample {
                    name: reference.into(),
                    file: "bank.ufs".into(),
                    offset: 0,
                    len: None,
                    channels: 1,
                    frames: 96_000,
                    rate: 48_000,
                    keystream: None,
                    raw: None,
                },
                loops: Vec::new(),
            })
        }
        fn modules(&self) -> Vec<(String, Vec<u8>)> {
            Vec::new()
        }
    }

    let xml = r#"<Program Name="StartMs">
      <Layers><Layer><Keygroups><Keygroup><Oscillators>
        <SamplePlayer Bypass="0" SampleStartMillisecond="250" SamplePath="./tone.wav"/>
        <SamplePlayer Bypass="0" SampleStart="500" SampleStartMillisecond="100" SamplePath="./tone.wav"/>
        <SamplePlayer Bypass="0" SampleStartMillisecond="5000" SamplePath="./tone.wav"/>
      </Oscillators></Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &LongStub, &|_| Vec::new()).unwrap();
    let zones = &out.groups[0].zones;
    assert_eq!(zones.len(), 3);
    assert_eq!(zones[0].start, 12_000); // 0.25 s * 48_000 Hz
    assert_eq!(zones[1].start, 5_300); // 500 + 0.1 s * 48_000 Hz
    assert_eq!(zones[2].start, 96_000); // clamped to sample frames
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("SampleStartMillisecond")),
        "unexpected diagnostic: {:?}",
        out.diagnostics
    );
}

#[test]
fn w11_xpander_filter_all_modes_0_through_14_and_drive_all_modes() {
    models::register_all();
    // All 15 XpanderFilter modes (0..=14) must build cleanly on keygroup, bus, and live KnobModel.
    for mode in 0..=14u8 {
        let xml = format!(
            r#"<Program Gain="1">
              <Auxs><AuxEffect Name="A" Bypass="0" Gain="1"><Inserts>
                <XpanderFilter Bypass="0" Freq="1200" Q="0.4" Drive="3" Mode="{mode}" Algorithm="0" Fat="0.8"/>
              </Inserts></AuxEffect></Auxs>
              <Layers><Layer Gain="1"><Keygroups><Keygroup>
                <Inserts>
                  <XpanderFilter Bypass="0" Freq="1200" Q="0.4" Drive="3" Mode="{mode}" Algorithm="1" Fat="0.8"/>
                </Inserts>
                <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
              </Keygroup></Keygroups></Layer></Layers>
            </Program>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
        let kg_eff = out.groups[0].inserts[0]
            .as_ref()
            .unwrap_or_else(|| panic!("keygroup XpanderFilter mode {mode} dropped"));
        let bus_eff = out
            .buses
            .iter()
            .find(|b| b.name == "A")
            .and_then(|b| b.inserts.first())
            .and_then(Option::as_ref)
            .unwrap_or_else(|| panic!("bus XpanderFilter mode {mode} dropped"));
        for eff in [kg_eff, bus_eff] {
            let ir::EffectKind::Filter(f) = &eff.kind else {
                panic!("mode {mode}: expected Filter, got {:?}", eff.kind);
            };
            match mode {
                0..=11 => assert!(matches!(
                    f.ladder,
                    Some(ir::Ladder::Explicit { taps, .. } | ir::Ladder::ZeroDelay(taps)) if taps == mode + 1
                )),
                12 => assert!(matches!(
                    f.ladder,
                    Some(ir::Ladder::SvDual {
                        mode: ir::SvDualMode::ParLpHp,
                        ..
                    })
                )),
                13 => assert!(matches!(
                    f.ladder,
                    Some(ir::Ladder::SvDual {
                        mode: ir::SvDualMode::SerLpHp,
                        ..
                    })
                )),
                14 => assert!(matches!(
                    f.ladder,
                    Some(ir::Ladder::SvDual {
                        mode: ir::SvDualMode::ParBpBp,
                        ..
                    })
                )),
                _ => panic!("unexpected mode {mode}"),
            }
        }
        // Live KnobModel evaluation matches across all modes 0..=14.
        let live = models::XPANDER_FILTER
            .build_fresh(&[1200.0, 0.4, 3.0, f32::from(mode), 0.0, 0.8])
            .unwrap_or_else(|| panic!("live XPANDER_FILTER mode {mode} returned None"));
        assert_eq!(live.kind, bus_eff.kind);
    }

    // All Drive modes 0..=3 map onto distinct saturation curves (never None).
    let mut curves = Vec::new();
    for mode in 0..=3u8 {
        let xml = format!(
            r#"<Program Gain="1"><Inserts><Drive Bypass="0" DriveAmount="0.6" Mode="{mode}"/></Inserts></Program>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
        assert!(
            out.diagnostics.is_empty(),
            "Drive mode {mode} emitted diagnostics: {:?}",
            out.diagnostics
        );
        let eff = out.inserts[0]
            .as_ref()
            .unwrap_or_else(|| panic!("Drive mode {mode} dropped"));
        assert!(eff.output.is_finite() && eff.output > 0.0);
        let ir::EffectKind::Shaper(s) = &eff.kind else {
            panic!("Drive mode {mode}: expected Shaper, got {:?}", eff.kind);
        };
        curves.push(s.curve.clone());
    }
    assert!(matches!(curves[0], ir::DriveCurve::Tanh(_)));
    assert!(matches!(curves[1], ir::DriveCurve::Saturate(_)));
    assert!(matches!(curves[2], ir::DriveCurve::Atan(_)));
    assert!(matches!(curves[3], ir::DriveCurve::Fold(_)));
}

#[test]
fn w11_gate_reverb_parametric_eq_8band_dual_delay_and_multi_envelope() {
    // 1. GateReverb on bus: wet path gets Reverb + Gate (dry stays ungated in parallel).
    let gr_xml = r#"<Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        Program.auxEffects[1].inserts[1]:setParameter("GateTime", 0.5)
      ]]></script></ScriptProcessor></Scripts>
      <Auxs><AuxEffect Name="Gated" Bypass="0" Gain="1"><Inserts>
        <GateReverb Bypass="0" DecayTime="2.0" GateTime="0.25" HighDamp="0.3" PreDelay="0.01" SyncToHost="0" Mix="0.5"/>
      </Inserts></AuxEffect></Auxs>
    </Program>"#;
    let gr_out = translate(
        roxmltree::Document::parse(gr_xml).unwrap().root_element(),
        "Presets",
        &Stub,
        &|_| Vec::new(),
    )
    .unwrap();
    assert!(ir::validate(&gr_out).is_empty());
    let wet_bus_idx = gr_out
        .buses
        .iter()
        .position(|b| {
            b.inserts.len() == 2
                && matches!(
                    b.inserts[0].as_ref().map(|e| &e.kind),
                    Some(ir::EffectKind::Reverb(_))
                )
                && matches!(
                    b.inserts[1].as_ref().map(|e| &e.kind),
                    Some(ir::EffectKind::Gate(_))
                )
        })
        .expect("GateReverb wet bus with [Reverb, Gate]");
    let Some(ir::EffectKind::Gate(g)) = gr_out.buses[wet_bus_idx].inserts[1]
        .as_ref()
        .map(|e| &e.kind)
    else {
        panic!("expected Gate on wet bus slot 1");
    };
    assert!((g.hold_ms - 250.0).abs() < 1e-3);
    // Live GateTime knob updates the companion Gate slot's hold_ms.
    let gate_km = gr_out
        .slot_models
        .iter()
        .find(|(at, slot, _)| *at == ir::RackAt::Bus((wet_bus_idx - 1) as u8) && *slot == 1)
        .map(|(_, _, km)| km)
        .expect("GateReverb companion Gate KnobModel");
    let moved_gate = ir::eval_model_effect(
        gate_km.id,
        &[0.5, 0.0],
        gr_out.buses[wet_bus_idx].inserts[1].as_ref().unwrap(),
    )
    .unwrap();
    let ir::EffectKind::Gate(g2) = moved_gate.kind else {
        panic!("expected Gate");
    };
    assert!((g2.hold_ms - 500.0).abs() < 1e-3);

    // 2. ParametricEQ: all 8 bands wired across 2 Eq slots with per-band shapes.
    let peq_xml = r#"<Program Gain="1">
      <Auxs><AuxEffect Name="EQ" Bypass="0" Gain="1"><Inserts>
        <ParametricEQ Bypass="0"
          Enable1="1" Freq1="80" Gain1="0" Q1="0.707"
          Enable2="1" Freq2="200" Gain2="4" Q2="0.707"
          Enable3="1" Freq3="500" Gain3="-3" Q3="1.2"
          Enable4="1" Freq4="1000" Gain4="2" Q4="1.5"
          Enable5="1" Freq5="2000" Gain5="-2" Q5="1.0"
          Enable6="1" Freq6="4000" Gain6="3" Q6="1.4"
          Enable7="1" Freq7="8000" Gain7="5" Q7="0.707"
          Enable8="1" Freq8="14000" Gain8="0" Q8="0.707"/>
      </Inserts></AuxEffect></Auxs>
    </Program>"#;
    let peq_out = translate(
        roxmltree::Document::parse(peq_xml).unwrap().root_element(),
        "Presets",
        &Stub,
        &|_| Vec::new(),
    )
    .unwrap();
    assert!(
        peq_out.diagnostics.is_empty(),
        "8-band ParametricEQ emitted diagnostics: {:?}",
        peq_out.diagnostics
    );
    let eq_bus = peq_out.buses.iter().find(|b| b.name == "EQ").unwrap();
    assert_eq!(eq_bus.inserts.len(), 2);
    let Some(ir::EffectKind::Eq(lo4)) = eq_bus.inserts[0].as_ref().map(|e| &e.kind) else {
        panic!("expected Eq slot 0");
    };
    let Some(ir::EffectKind::Eq(hi4)) = eq_bus.inserts[1].as_ref().map(|e| &e.kind) else {
        panic!("expected Eq slot 1");
    };
    assert_eq!(
        lo4.map(|b| b.shape),
        [
            ir::Shape::HighPass,
            ir::Shape::LowShelf,
            ir::Shape::Peak,
            ir::Shape::Peak
        ]
    );
    assert_eq!(
        hi4.map(|b| b.shape),
        [
            ir::Shape::Peak,
            ir::Shape::Peak,
            ir::Shape::HighShelf,
            ir::Shape::LowPass
        ]
    );
    assert!((hi4[2].gain_db - 5.0).abs() < 1e-6);
    assert!((hi4[3].hz - 14_000.0).abs() < 1e-3);

    // 3. DualDelay: DelayRatio, PeakFreq/PeakGain/PeakQ, and ModDepth wired.
    let dd_xml = r#"<Program Gain="1"><Inserts>
      <DualDelay Bypass="0" SyncToHost="0" DelayTime="0.4" DelayRatio="0.5"
        Feedback="0.4" Mix="0.5" PeakFreq="2500" PeakGain="6" PeakQ="2.0" ModDepth="0.4"/>
    </Inserts></Program>"#;
    let dd_out = translate(
        roxmltree::Document::parse(dd_xml).unwrap().root_element(),
        "Presets",
        &Stub,
        &|_| Vec::new(),
    )
    .unwrap();
    assert!(
        dd_out.diagnostics.is_empty(),
        "DualDelay emitted diagnostics: {:?}",
        dd_out.diagnostics
    );
    let Some(ir::EffectKind::Delay(d)) = dd_out.inserts[0].as_ref().map(|e| &e.kind) else {
        panic!("expected Delay");
    };
    // base=400 ms, DelayRatio=0.5 -> L=400 ms, R=200 ms => mid=300 ms, spread=-100 ms.
    assert_eq!(d.time, ir::DelayTime::Ms(300.0));
    assert!((d.spread_ms - (-100.0)).abs() < 1e-4);
    assert!((d.depth_ms - 4.0).abs() < 1e-4);
    let shelf = d.high_shelf.expect("DualDelay Peak EQ wired");
    assert_eq!(shelf.shape, ir::Shape::Peak);
    assert!((shelf.hz - 2500.0).abs() < 1e-3);
    assert!((shelf.gain_db - 6.0).abs() < 1e-4);
    assert!((shelf.q - 2.0).abs() < 1e-4);

    // 4. DataEnvelope / MultiEnvelope preserve sustain & loop start/end.
    let env_xml = r#"<Program Gain="1">
      <Modulators>
        <DataEnvelope Name="LoopEnv" Bypass="0" Speed="1" Depth="1" LoopMode="1" LoopStart="1" LoopEnd="2">
          <Point Time="0.05" Level="0.5" Curve="0"/>
          <Point Time="0.10" Level="1.0" Curve="0"/>
          <Point Time="0.20" Level="0.4" Curve="0"/>
          <Point Time="0.30" Level="0.0" Curve="0"/>
        </DataEnvelope>
        <MultiEnvelope Name="SusEnv" Bypass="0" Speed="1">
          <Point Time="0.05" Level="1.0" Curve="0"/>
          <Point Time="0.15" Level="0.6" Curve="0" Sustain="1"/>
          <Point Time="0.25" Level="0.0" Curve="0"/>
        </MultiEnvelope>
      </Modulators>
      <Layers><Layer Gain="1"><Keygroups><Keygroup>
        <Connections>
          <SignalConnection Ratio="1" Source="$Program/LoopEnv" Destination="Pan" ConnectionMode="0" Bypass="0"/>
        </Connections>
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
          <Connections>
            <SignalConnection Ratio="12" Source="$Program/SusEnv" Destination="Pitch" ConnectionMode="0" Bypass="0"/>
          </Connections>
        </SamplePlayer></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let env_out = translate(
        roxmltree::Document::parse(env_xml).unwrap().root_element(),
        "Presets",
        &Stub,
        &|_| Vec::new(),
    )
    .unwrap();
    assert!(
        env_out.diagnostics.is_empty(),
        "DataEnvelope/MultiEnvelope emitted diagnostics: {:?}",
        env_out.diagnostics
    );
    let envs = &env_out.groups[0].envelopes;
    assert_eq!(envs.len(), 2);
    let loop_bp = envs
        .iter()
        .find(|e| e.points.len() == 4)
        .expect("LoopEnv breakpoints");
    assert_eq!(loop_bp.sustain, Some(2));
    assert_eq!(loop_bp.loop_from, Some(1));
    let sus_bp = envs
        .iter()
        .find(|e| e.points.len() == 3)
        .expect("SusEnv breakpoints");
    assert_eq!(sus_bp.sustain, Some(1));
    assert_eq!(sus_bp.loop_from, None);
}

#[test]
fn w11_ignored_rs_honestly_reports_unread_attrs_and_accepts_wired_attrs() {
    let xml = r#"<Program Gain="1">
      <Modulators>
        <VoiceModulator Name="VM" Bypass="0" NumSteps="4"/>
        <Drunk Name="DR" Bypass="0" Rate="2" Step="0.5" TriggerMode="1"/>
        <MultiEnvelope Name="ME" Bypass="0" Speed="1" Smooth="0.2">
          <Point Time="0.1" Level="1" Sustain="1"/>
        </MultiEnvelope>
      </Modulators>
      <Layers><Layer Gain="1"><Keygroups><Keygroup>
        <Oscillators>
          <SamplePlayer Bypass="0" SamplePath="./a.wav" InterpolationMode="2" SampleStartMillisecond="10"/>
        </Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    let feats: Vec<&str> = out.diagnostics.iter().map(|d| d.feature.as_str()).collect();
    for expected in ["ignored Drunk.TriggerMode", "ignored MultiEnvelope.Smooth"] {
        assert!(
            feats.contains(&expected),
            "expected honest diagnostic {expected:?}, got {feats:?}"
        );
    }
    for forbidden in [
        "ignored VoiceModulator.NumSteps",
        "ignored SamplePlayer.InterpolationMode",
        "ignored SamplePlayer.SampleStartMillisecond",
        "ignored Point.Sustain",
    ] {
        assert!(
            !feats.contains(&forbidden),
            "wired attr should not be ignored: {forbidden:?}, got {feats:?}"
        );
    }
}

#[test]
fn sample_player_interpolation_and_script_leaves_are_consumed_in_context() {
    for (value, expected) in [
        ("0", Some(ir::Interpolation::Standard)),
        ("1", Some(ir::Interpolation::High)),
        ("2", Some(ir::Interpolation::Perfect)),
        ("3", None),
    ] {
        let xml = format!(
            r#"<Program><Scripts><ScriptProcessor>
            <script>function onInit() end</script><state>return {{}}</state>
            </ScriptProcessor></Scripts><Layers><Layer><Keygroups><Keygroup><Oscillators>
            <SamplePlayer SamplePath="./a.wav" InterpolationMode="{value}"/>
            </Oscillators></Keygroup></Keygroups></Layer></Layers></Program>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
        assert_eq!(out.groups[0].interpolation(), expected);
        assert!(!out.diagnostics.iter().any(|d| matches!(
            d.feature.as_str(),
            "ignored element script"
                | "ignored element state"
                | "ignored SamplePlayer.InterpolationMode"
        )));
        assert_eq!(
            out.diagnostics
                .iter()
                .any(|d| d.feature == "unsupported SamplePlayer.InterpolationMode"),
            expected.is_none()
        );
    }
}

#[test]
fn sample_player_interpolation_prefers_the_enabled_slot() {
    let xml = r#"<Program><Layers><Layer><Keygroups><Keygroup><Oscillators>
        <SamplePlayer Bypass="1" SamplePath="./a.wav" InterpolationMode="1"/>
        <SamplePlayer Bypass="0" SamplePath="./b.wav" InterpolationMode="2"/>
        <SamplePlayer Bypass="1" SamplePath="./c.wav" InterpolationMode="1"/>
        </Oscillators></Keygroup></Keygroups></Layer></Layers></Program>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(
        out.groups[0].interpolation(),
        Some(ir::Interpolation::Perfect)
    );
    assert_eq!(
        out.groups[0].slot_interpolation(0),
        Some(ir::Interpolation::High)
    );
    assert_eq!(out.groups[0].slot_interpolation(1), None);
    assert_eq!(
        out.groups[0].slot_interpolation(2),
        Some(ir::Interpolation::High)
    );
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.feature.contains("interpolator")),
        "per-slot overrides should resolve mixed keygroups without diagnostics: {:?}",
        out.diagnostics
    );
}

#[test]
fn voice_modulator_routes_steps_legato_and_honors_bypass() {
    let build = |bypass: u8, legato: u8| {
        let xml = format!(
            r#"<Program Gain="1">
              <Modulators><VoiceModulator Name="VM1" Bypass="{bypass}" Legato="{legato}" NumSteps="4"/></Modulators>
              <Layers><Layer Gain="1"><Keygroups><Keygroup>
                <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav">
                  <Connections><SignalConnection Ratio="7" Source="$Program/VM1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
                </SamplePlayer></Oscillators>
              </Keygroup></Keygroups></Layer></Layers>
            </Program>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap()
    };

    let active = build(0, 1);
    assert!(
        active.groups[0].mods.iter().any(|m| {
            !m.bypass
                && m.route.source
                    == ir::Source::VoiceStep {
                        steps: 4,
                        legato: true,
                    }
                && m.route.target == ir::ParamAddr::Pitch
                && (m.route.span - 7.0).abs() < 1e-6
        }),
        "active VoiceModulator must emit a VoiceStep pitch route: {:?}",
        active.groups[0].mods
    );

    let bypassed = build(1, 0);
    assert!(
        !bypassed.groups[0]
            .mods
            .iter()
            .any(|m| matches!(m.route.source, ir::Source::VoiceStep { .. })),
        "bypassed VoiceModulator must not emit an active VoiceStep route: {:?}",
        bypassed.groups[0].mods
    );
    assert!(
        !bypassed
            .diagnostics
            .iter()
            .any(|d| d.impact != ir::Impact::Latent),
        "bypassed VoiceModulator should only emit latent diagnostics: {:?}",
        bypassed.diagnostics
    );
}

#[test]
fn bypassed_amp_envelope_is_excluded_from_keygroup_gain() {
    let bypassed_only = r#"<Program Gain="1">
      <Modulators>
        <DAHDSR Name="Env1" Bypass="1" AttackTime="0.5" DecayTime="0.2" SustainLevel="0.2" ReleaseTime="0.8"/>
      </Modulators>
      <Layers><Layer Gain="1"><Keygroups><Keygroup>
        <Connections>
          <SignalConnection Ratio="1" Source="$Program/Env1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
        </Connections>
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc = roxmltree::Document::parse(bypassed_only).unwrap();
    let out = translate(doc.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(
        out.groups[0].envelope,
        ir::Envelope::GATE,
        "bypassed DAHDSR feeding Gain must be excluded and fall back to GATE"
    );

    let bypassed_then_active = r#"<Program Gain="1">
      <Modulators>
        <DAHDSR Name="Env1" Bypass="1" AttackTime="0.5" DecayTime="0.2" SustainLevel="0.2" ReleaseTime="0.8"/>
        <DAHDSR Name="Env2" Bypass="0" AttackTime="0.12" DecayTime="0.25" SustainLevel="0.6" ReleaseTime="0.34"/>
      </Modulators>
      <Layers><Layer Gain="1"><Keygroups><Keygroup>
        <Connections>
          <SignalConnection Ratio="1" Source="$Program/Env1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
          <SignalConnection Ratio="1" Source="$Program/Env2" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
        </Connections>
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#;
    let doc2 = roxmltree::Document::parse(bypassed_then_active).unwrap();
    let out2 = translate(doc2.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert!((out2.groups[0].envelope.attack - 0.12).abs() < 1e-4);
    assert!((out2.groups[0].envelope.release - 0.34).abs() < 1e-4);
    assert!((out2.groups[0].envelope.sustain - 0.6).abs() < 1e-4);
}

#[test]
fn bypassed_script_event_modulation_source_is_ignored() {
    let make_xml = |bypass: &str| {
        format!(
            r#"<Program Gain="1">
      <ControlSignalSources>
        <ScriptEventModulation Name="Script Event Modulation 1" Bypass="{bypass}" EventId="2" Bipolar="0"/>
      </ControlSignalSources>
      <Layers><Layer Gain="1"><Keygroups><Keygroup>
        <Connections>
          <SignalConnection Ratio="1" Source="$Program/Script Event Modulation 1" Destination="Gain" Bypass="0" Inverted="0"/>
          <SignalConnection Ratio="12" Source="$Program/Script Event Modulation 1" Destination="Pitch" Bypass="0" Inverted="0"/>
        </Connections>
        <Oscillators><SamplePlayer Bypass="0" SamplePath="./a.wav"/></Oscillators>
      </Keygroup></Keygroups></Layer></Layers>
    </Program>"#
        )
    };
    let xml_bypassed = make_xml("1");
    let doc_bypassed = roxmltree::Document::parse(&xml_bypassed).unwrap();
    let out_bypassed = translate(doc_bypassed.root_element(), "Presets", &Stub, &|_| {
        Vec::new()
    })
    .unwrap();
    assert!(
        out_bypassed.groups[0].mods.is_empty(),
        "bypassed ScriptEventModulation source must emit no modulation routes: {:?}",
        out_bypassed.groups[0].mods
    );

    let xml_active = make_xml("0");
    let doc_active = roxmltree::Document::parse(&xml_active).unwrap();
    let out_active =
        translate(doc_active.root_element(), "Presets", &Stub, &|_| Vec::new()).unwrap();
    assert_eq!(
        out_active.groups[0].mods.len(),
        2,
        "active ScriptEventModulation source must emit Gain and Pitch routes"
    );
}
