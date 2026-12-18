use super::*;

/// Generates a bidirectional pair of `const fn` mappers from a single variant table.
macro_rules! bidi_enum {
    // 1-to-1 unit variants with identical names on both sides.
    (unit $map:ident / $unmap:ident : $spec:ty => $ir:ty { $($var:ident),+ $(,)? }) => {
        pub(super) const fn $map(v: $spec) -> $ir {
            match v { $(<$spec>::$var => <$ir>::$var),+ }
        }
        pub(super) const fn $unmap(v: $ir) -> $spec {
            match v { $(<$ir>::$var => <$spec>::$var),+ }
        }
    };
    // Total pattern-paired bidirectional mapping.
    (total $map:ident / $unmap:ident : $spec:ty => $ir:ty { $($sp:pat => $ie:expr ; $ip:pat => $se:expr),+ $(,)? }) => {
        pub(super) const fn $map(v: $spec) -> $ir {
            match v { $($sp => $ie),+ }
        }
        pub(super) const fn $unmap(v: $ir) -> $spec {
            match v { $($ip => $se),+ }
        }
    };
    // Partial reverse mapping (IR has variants not representable in `.kontra`).
    (partial $map:ident / $unmap:ident : $spec:ty => $ir:ty { $($sp:pat => $ie:expr ; $ip:pat => $se:expr),+ $(,)? }) => {
        pub(super) const fn $map(v: $spec) -> $ir {
            match v { $($sp => $ie),+ }
        }
        pub(super) const fn $unmap(v: $ir) -> Option<$spec> {
            Some(match v { $($ip => $se,)+ _ => return None })
        }
    };
}

bidi_enum!(unit map_steal / unmap_steal : StealSpec => ir::Steal {
    Oldest, Newest, Highest, Lowest, Quietest
});
bidi_enum!(unit map_note_expr / unmap_note_expr : NoteExprSpec => ir::NoteExpr {
    Pressure, Brightness, Vibrato, Expression, Tune, Gain, Pan
});
bidi_enum!(unit map_pass / unmap_pass : PassSpec => ir::Pass {
    Low, High, Band, Notch
});
bidi_enum!(unit map_eq_shape / unmap_eq_shape : EqShapeSpec => ir::Shape {
    Peak, LowShelf, HighShelf, HighPass, LowPass
});
bidi_enum!(unit map_join / unmap_join : JoinSpec => ir::Join {
    And, AndNot, Or
});
bidi_enum!(unit map_rr_scope / unmap_rr_scope : RrScopeSpec => ir::RrScope {
    Global, Key, Group
});
bidi_enum!(unit map_xfade_law / unmap_xfade_law : CrossfadeLawSpec => ir::CrossfadeLaw {
    Linear, EqualPower
});
bidi_enum!(unit map_trigger / unmap_trigger : TriggerSpec => ir::Trigger {
    Attack, Release, First, Legato
});

bidi_enum!(total map_detector / unmap_detector : DetectorSpec => ir::Detector {
    DetectorSpec::Input => ir::Detector::Input ; ir::Detector::Input => DetectorSpec::Input,
    DetectorSpec::Output => ir::Detector::Output ; ir::Detector::Output => DetectorSpec::Output,
    DetectorSpec::Trigger => ir::Detector::Trigger ; ir::Detector::Trigger => DetectorSpec::Trigger,
    DetectorSpec::Enhanced => ir::Detector::Enhanced ; ir::Detector::Enhanced => DetectorSpec::Enhanced,
    DetectorSpec::Bus { auto_release } => ir::Detector::Bus { auto_release } ;
    ir::Detector::Bus { auto_release } => DetectorSpec::Bus { auto_release },
});

bidi_enum!(total map_layout / unmap_layout : ChannelLayoutSpec => ir::ChannelLayout {
    ChannelLayoutSpec::Mono => ir::ChannelLayout::Mono ; ir::ChannelLayout::Mono => ChannelLayoutSpec::Mono,
    ChannelLayoutSpec::Stereo => ir::ChannelLayout::Stereo ; ir::ChannelLayout::Stereo => ChannelLayoutSpec::Stereo,
    ChannelLayoutSpec::Multi { channels } => ir::ChannelLayout::Multi(channels) ;
    ir::ChannelLayout::Multi(channels) => ChannelLayoutSpec::Multi { channels },
    ChannelLayoutSpec::Surround51 => ir::ChannelLayout::Surround51 ; ir::ChannelLayout::Surround51 => ChannelLayoutSpec::Surround51,
    ChannelLayoutSpec::Surround71 => ir::ChannelLayout::Surround71 ; ir::ChannelLayout::Surround71 => ChannelLayoutSpec::Surround71,
    ChannelLayoutSpec::Ambisonics { order } => ir::ChannelLayout::Ambisonics { order } ;
    ir::ChannelLayout::Ambisonics { order } => ChannelLayoutSpec::Ambisonics { order },
});

bidi_enum!(total map_curve / unmap_curve : CurveSpec => ir::Curve {
    CurveSpec::Decibels { range } => ir::Curve::Decibels(range) ; ir::Curve::Decibels(range) => CurveSpec::Decibels { range },
    CurveSpec::Depth { power } => ir::Curve::Depth { power } ; ir::Curve::Depth { power } => CurveSpec::Depth { power },
    CurveSpec::Squared => ir::Curve::Squared ; ir::Curve::Squared => CurveSpec::Squared,
    CurveSpec::Falling => ir::Curve::Falling ; ir::Curve::Falling => CurveSpec::Falling,
    CurveSpec::Signed => ir::Curve::Signed ; ir::Curve::Signed => CurveSpec::Signed,
});

bidi_enum!(total map_xfade_ctrl / unmap_xfade_ctrl : CrossfadeControlSpec => ir::CrossfadeControl {
    CrossfadeControlSpec::Velocity => ir::CrossfadeControl::Velocity ; ir::CrossfadeControl::Velocity => CrossfadeControlSpec::Velocity,
    CrossfadeControlSpec::Key => ir::CrossfadeControl::Key ; ir::CrossfadeControl::Key => CrossfadeControlSpec::Key,
    CrossfadeControlSpec::Cc { cc } => ir::CrossfadeControl::Cc(cc) ; ir::CrossfadeControl::Cc(cc) => CrossfadeControlSpec::Cc { cc },
});

bidi_enum!(total map_time_scale / unmap_time_scale : TimeScaleSpec => ir::TimeScale {
    TimeScaleSpec::Linear { power } => ir::TimeScale::Linear { power } ; ir::TimeScale::Linear { power } => TimeScaleSpec::Linear { power },
    TimeScaleSpec::LogKnob { floor_ms, power } => ir::TimeScale::LogKnob { floor_ms, power } ;
    ir::TimeScale::LogKnob { floor_ms, power } => TimeScaleSpec::LogKnob { floor_ms, power },
});

bidi_enum!(partial map_source / unmap_source : SourceSpec => ir::Source {
    SourceSpec::Velocity => ir::Source::Velocity ; ir::Source::Velocity => SourceSpec::Velocity,
    SourceSpec::ReleaseVelocity => ir::Source::ReleaseVelocity ; ir::Source::ReleaseVelocity => SourceSpec::ReleaseVelocity,
    SourceSpec::Controller { cc } => ir::Source::Controller(cc) ; ir::Source::Controller(cc) => SourceSpec::Controller { cc },
    SourceSpec::ControllerFrom { cc, start } => ir::Source::ControllerFrom { cc, start } ;
    ir::Source::ControllerFrom { cc, start } => SourceSpec::ControllerFrom { cc, start },
    SourceSpec::PitchBend => ir::Source::PitchBend ; ir::Source::PitchBend => SourceSpec::PitchBend,
    SourceSpec::Pressure => ir::Source::Pressure ; ir::Source::Pressure => SourceSpec::Pressure,
    SourceSpec::NoteExpr { expr } => ir::Source::NoteExpr(map_note_expr(expr)) ;
    ir::Source::NoteExpr(expr) => SourceSpec::NoteExpr { expr: unmap_note_expr(expr) },
    SourceSpec::PerNoteCc { registered, index } => ir::Source::PerNoteCc { registered, index } ;
    ir::Source::PerNoteCc { registered, index } => SourceSpec::PerNoteCc { registered, index },
    SourceSpec::Key => ir::Source::Key ; ir::Source::Key => SourceSpec::Key,
    SourceSpec::Constant => ir::Source::Constant ; ir::Source::Constant => SourceSpec::Constant,
    SourceSpec::HeldTime { span_ms } => ir::Source::HeldTime { span_ms } ;
    ir::Source::HeldTime { span_ms } => SourceSpec::HeldTime { span_ms },
    SourceSpec::Random { bipolar } => ir::Source::Random { bipolar } ;
    ir::Source::Random { bipolar } => SourceSpec::Random { bipolar },
});

bidi_enum!(partial map_osc_wave / unmap_osc_wave : OscWaveSpec => ir::Wave {
    OscWaveSpec::Sine => ir::Wave::Sine ; ir::Wave::Sine => OscWaveSpec::Sine,
    OscWaveSpec::Saw => ir::Wave::Saw ; ir::Wave::Saw => OscWaveSpec::Saw,
    OscWaveSpec::Ramp => ir::Wave::Ramp ; ir::Wave::Ramp => OscWaveSpec::Ramp,
    OscWaveSpec::Square { width } => ir::Wave::Square { width } ; ir::Wave::Square { width } => OscWaveSpec::Square { width },
    OscWaveSpec::Triangle => ir::Wave::Triangle ; ir::Wave::Triangle => OscWaveSpec::Triangle,
    OscWaveSpec::Noise => ir::Wave::Random ; ir::Wave::Random => OscWaveSpec::Noise,
});

const fn map_bell(b: BellSpec) -> ir::Bell {
    ir::Bell {
        shape: map_eq_shape(b.shape),
        hz: b.hz,
        q: b.q,
        gain_db: b.gain_db,
    }
}

const fn unmap_bell(b: ir::Bell) -> BellSpec {
    BellSpec {
        shape: unmap_eq_shape(b.shape),
        hz: b.hz,
        q: b.q,
        gain_db: b.gain_db,
    }
}

pub(super) fn map_graph(spec: &AudioGraphSpec) -> ir::AudioGraph {
    let effects = spec
        .effects
        .iter()
        .map(|e| {
            let (kind, bypass, output, dry) = match *e {
                GraphEffectSpec::Gain {
                    gain,
                    bypass,
                    output,
                    dry,
                } => (ir::EffectKind::Gain(gain), bypass, output, dry),
                GraphEffectSpec::Compressor {
                    threshold_db,
                    ratio,
                    knee_db,
                    attack_ms,
                    release_ms,
                    makeup_db,
                    makeup_slope,
                    link,
                    mix,
                    detector,
                    sidechain_hz,
                    bypass,
                    output,
                    dry,
                } => (
                    ir::EffectKind::Compressor(ir::Compressor {
                        threshold_db,
                        ratio,
                        knee_db,
                        attack_ms,
                        release_ms,
                        makeup_db,
                        makeup_slope,
                        link,
                        link_mode: if link {
                            ir::CompLinkMode::StereoMax
                        } else {
                            ir::CompLinkMode::Unlinked
                        },
                        mix,
                        detector: map_detector(detector),
                        sidechain_hz,
                        sidechain_bus: None,
                    }),
                    bypass,
                    output,
                    dry,
                ),
                GraphEffectSpec::Invert {
                    phase,
                    swap,
                    bypass,
                    output,
                    dry,
                } => (ir::EffectKind::Invert { phase, swap }, bypass, output, dry),
                GraphEffectSpec::Stereo {
                    width,
                    pan,
                    bypass,
                    output,
                    dry,
                } => (ir::EffectKind::Stereo { width, pan }, bypass, output, dry),
                GraphEffectSpec::Filter {
                    pass,
                    hz,
                    stages,
                    damping,
                    gain,
                    octaves,
                    q_octaves,
                    bypass,
                    output,
                    dry,
                } => (
                    ir::EffectKind::Filter(ir::Filter {
                        pass: map_pass(pass),
                        hz,
                        stages,
                        ladder: None,
                        damping,
                        gain,
                        octaves,
                        q_octaves,
                        band_2v1: false,
                    }),
                    bypass,
                    output,
                    dry,
                ),
                GraphEffectSpec::Eq {
                    bands,
                    hp_hz,
                    lp_hz,
                    bypass,
                    output,
                    dry,
                } => {
                    let bands = bands.map(map_bell);
                    let kind = if hp_hz.is_some() || lp_hz.is_some() {
                        ir::EffectKind::EqPass {
                            bands,
                            hp_hz,
                            lp_hz,
                        }
                    } else {
                        ir::EffectKind::Eq(bands)
                    };
                    (kind, bypass, output, dry)
                }
                GraphEffectSpec::Sends {
                    levels,
                    bypass,
                    output,
                    dry,
                } => (ir::EffectKind::Sends(levels), bypass, output, dry),
            };
            ir::Effect {
                kind,
                bypass,
                output,
                dry,
            }
        })
        .collect();
    let ids = |v: &[u32]| v.iter().copied().map(ir::EffectId).collect();
    let nodes = spec
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| ir::GraphNode {
            id: ir::NodeId(u16::try_from(i).unwrap_or(u16::MAX)),
            kind: match n {
                GraphNodeSpec::GroupInput { group } => {
                    ir::GraphNodeKind::GroupInput { group: *group }
                }
                GraphNodeSpec::Bus {
                    name,
                    effects,
                    gain_db,
                    pan,
                    layout,
                    to_main,
                } => ir::GraphNodeKind::Bus {
                    name: name.clone(),
                    effects: ids(effects),
                    gain_db: *gain_db,
                    pan: *pan,
                    layout: map_layout(*layout),
                    to_main: *to_main,
                },
                GraphNodeSpec::Rack { effects, layout } => ir::GraphNodeKind::Rack {
                    effects: ids(effects),
                    layout: map_layout(*layout),
                },
                GraphNodeSpec::Split {
                    pre_amp,
                    post_amp,
                    amp_gain,
                    amp_pan,
                } => ir::GraphNodeKind::Split {
                    pre_amp: ids(pre_amp),
                    post_amp: ids(post_amp),
                    amp_gain: *amp_gain,
                    amp_pan: *amp_pan,
                },
                GraphNodeSpec::Mix { gain, pan } => ir::GraphNodeKind::Mix {
                    gain: *gain,
                    pan: *pan,
                },
                GraphNodeSpec::Output { bus_index, layout } => ir::GraphNodeKind::Output {
                    bus_index: *bus_index,
                    layout: map_layout(*layout),
                },
            },
        })
        .collect();
    let edges = spec
        .edges
        .iter()
        .map(|e| ir::GraphEdge {
            from: ir::NodeId(e.from),
            to: ir::NodeId(e.to),
            gain: e.gain,
            post_fader: e.post_fader,
            sidechain: e.sidechain,
        })
        .collect();
    ir::AudioGraph {
        nodes,
        edges,
        effects,
    }
}

pub(super) fn unmap_graph(graph: &ir::AudioGraph) -> Result<AudioGraphSpec, Error> {
    let effects = graph
        .effects
        .iter()
        .map(|e| {
            let (bypass, output, dry) = (e.bypass, e.output, e.dry);
            Ok(match &e.kind {
                ir::EffectKind::Gain(gain) => GraphEffectSpec::Gain {
                    gain: *gain,
                    bypass,
                    output,
                    dry,
                },
                ir::EffectKind::Compressor(c) => GraphEffectSpec::Compressor {
                    threshold_db: c.threshold_db,
                    ratio: c.ratio,
                    knee_db: c.knee_db,
                    attack_ms: c.attack_ms,
                    release_ms: c.release_ms,
                    makeup_db: c.makeup_db,
                    makeup_slope: c.makeup_slope,
                    link: c.link,
                    mix: c.mix,
                    detector: unmap_detector(c.detector),
                    sidechain_hz: c.sidechain_hz,
                    bypass,
                    output,
                    dry,
                },
                ir::EffectKind::Invert { phase, swap } => GraphEffectSpec::Invert {
                    phase: *phase,
                    swap: *swap,
                    bypass,
                    output,
                    dry,
                },
                ir::EffectKind::Stereo { width, pan } => GraphEffectSpec::Stereo {
                    width: *width,
                    pan: *pan,
                    bypass,
                    output,
                    dry,
                },
                ir::EffectKind::Filter(f) if f.ladder.is_none() => GraphEffectSpec::Filter {
                    pass: unmap_pass(f.pass),
                    hz: f.hz,
                    stages: f.stages,
                    damping: f.damping,
                    gain: f.gain,
                    octaves: f.octaves,
                    q_octaves: f.q_octaves,
                    bypass,
                    output,
                    dry,
                },
                ir::EffectKind::Eq(bands) => GraphEffectSpec::Eq {
                    bands: bands.map(unmap_bell),
                    hp_hz: None,
                    lp_hz: None,
                    bypass,
                    output,
                    dry,
                },
                ir::EffectKind::EqPass {
                    bands,
                    hp_hz,
                    lp_hz,
                } => GraphEffectSpec::Eq {
                    bands: bands.map(unmap_bell),
                    hp_hz: *hp_hz,
                    lp_hz: *lp_hz,
                    bypass,
                    output,
                    dry,
                },
                ir::EffectKind::Sends(levels) => GraphEffectSpec::Sends {
                    levels: *levels,
                    bypass,
                    output,
                    dry,
                },
                other => {
                    return Err(Error::UnsupportedExport(format!(
                        "graph effect {other:?} cannot be exported losslessly to .kontra"
                    )));
                }
            })
        })
        .collect::<Result<_, Error>>()?;
    let raw = |v: &[ir::EffectId]| v.iter().map(|e| e.0).collect();
    let nodes = graph
        .nodes
        .iter()
        .map(|n| {
            Ok(match &n.kind {
                ir::GraphNodeKind::GroupInput { group } => GraphNodeSpec::GroupInput { group: *group },
                ir::GraphNodeKind::InstrumentBus { bus } => {
                    return Err(Error::UnsupportedExport(format!(
                        "graph node for instrument bus {bus}: prepare makes it, a file names the bus itself"
                    )));
                }
                ir::GraphNodeKind::Bus { name, effects, gain_db, pan, layout, to_main } => {
                    GraphNodeSpec::Bus {
                        name: name.clone(), effects: raw(effects), gain_db: *gain_db, pan: *pan,
                        layout: unmap_layout(*layout), to_main: *to_main,
                    }
                }
                ir::GraphNodeKind::Rack { effects, layout } => {
                    GraphNodeSpec::Rack { effects: raw(effects), layout: unmap_layout(*layout) }
                }
                ir::GraphNodeKind::Split { pre_amp, post_amp, amp_gain, amp_pan } => {
                    GraphNodeSpec::Split {
                        pre_amp: raw(pre_amp), post_amp: raw(post_amp),
                        amp_gain: *amp_gain, amp_pan: *amp_pan,
                    }
                }
                ir::GraphNodeKind::Mix { gain, pan } => GraphNodeSpec::Mix { gain: *gain, pan: *pan },
                ir::GraphNodeKind::Output { bus_index, layout } => {
                    GraphNodeSpec::Output { bus_index: *bus_index, layout: unmap_layout(*layout) }
                }
            })
        })
        .collect::<Result<_, Error>>()?;
    let edges = graph
        .edges
        .iter()
        .map(|e| GraphEdgeSpec {
            from: e.from.0,
            to: e.to.0,
            gain: e.gain,
            post_fader: e.post_fader,
            sidechain: e.sidechain,
        })
        .collect();
    Ok(AudioGraphSpec {
        nodes,
        edges,
        effects,
    })
}
