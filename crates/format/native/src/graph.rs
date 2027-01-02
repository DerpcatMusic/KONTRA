//! Bidirectional enum and [`kontra_ir::AudioGraph`] mappers for `.kontra` v2.

use kontra_format::Notes;
use kontra_ir as ir;

use crate::Error;
use crate::effects_schema::{map_effect, unmap_effect};
use crate::schema::{
    AudioGraphSpec, BalanceSpec, ChannelLayoutSpec, CrossfadeControlSpec, CrossfadeLawSpec,
    DialectSpec, EnergyChannelsSpec, Exp2Spec, GraphEdgeSpec, GraphNodeSpec, GroupKnobSpec,
    JoinSpec, LinkedSpec, RrScopeSpec, StealSpec, TriggerSpec,
};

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
}

bidi_enum!(unit map_steal / unmap_steal : StealSpec => ir::Steal {
    Oldest, Newest, Highest, Lowest, Quietest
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
bidi_enum!(unit map_balance / unmap_balance : BalanceSpec => ir::Balance {
    Linear, Cosine, HalfSine
});
bidi_enum!(unit map_energy_channels / unmap_energy_channels : EnergyChannelsSpec => ir::EnergyChannels {
    Loudest, Mean
});
bidi_enum!(unit map_group_knob / unmap_group_knob : GroupKnobSpec => ir::GroupKnob {
    Attack, Hold, Decay, Sustain, Release, InsertOutput
});
bidi_enum!(unit map_dialect / unmap_dialect : DialectSpec => ir::Dialect {
    Lua, Ksp
});

bidi_enum!(total map_exp2 / unmap_exp2 : Exp2Spec => ir::Exp2 {
    Exp2Spec::Exact => ir::Exp2::Exact ; ir::Exp2::Exact => Exp2Spec::Exact,
    Exp2Spec::Quadratic { c } => ir::Exp2::Quadratic { c } ;
    ir::Exp2::Quadratic { c } => Exp2Spec::Quadratic { c },
});

bidi_enum!(total map_linked / unmap_linked : LinkedSpec => ir::Linked {
    LinkedSpec::Knob { index } => ir::Linked::Knob(index) ; ir::Linked::Knob(index) => LinkedSpec::Knob { index },
    LinkedSpec::Slider { index } => ir::Linked::Slider(index) ; ir::Linked::Slider(index) => LinkedSpec::Slider { index },
    LinkedSpec::Switch { index } => ir::Linked::Switch(index) ; ir::Linked::Switch(index) => LinkedSpec::Switch { index },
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

bidi_enum!(total map_xfade_ctrl / unmap_xfade_ctrl : CrossfadeControlSpec => ir::CrossfadeControl {
    CrossfadeControlSpec::Velocity => ir::CrossfadeControl::Velocity ; ir::CrossfadeControl::Velocity => CrossfadeControlSpec::Velocity,
    CrossfadeControlSpec::Key => ir::CrossfadeControl::Key ; ir::CrossfadeControl::Key => CrossfadeControlSpec::Key,
    CrossfadeControlSpec::Cc { cc } => ir::CrossfadeControl::Cc(cc) ; ir::CrossfadeControl::Cc(cc) => CrossfadeControlSpec::Cc { cc },
});

pub(super) fn map_graph(spec: &AudioGraphSpec, notes: &mut Notes) -> ir::AudioGraph {
    let effects = spec.effects.iter().map(|e| map_effect(e, notes)).collect();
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
    let effects = graph.effects.iter().map(unmap_effect).collect();
    let raw = |v: &[ir::EffectId]| v.iter().map(|e| e.0).collect();
    let nodes = graph
        .nodes
        .iter()
        .map(|n| {
            Ok(match &n.kind {
                ir::GraphNodeKind::GroupInput { group } => {
                    GraphNodeSpec::GroupInput { group: *group }
                }
                ir::GraphNodeKind::InstrumentBus { bus } => {
                    return Err(Error::UnsupportedExport(format!(
                        "graph node for instrument bus {bus}: prepare makes it, a file names the bus itself"
                    )));
                }
                ir::GraphNodeKind::Bus {
                    name,
                    effects,
                    gain_db,
                    pan,
                    layout,
                    to_main,
                } => GraphNodeSpec::Bus {
                    name: name.clone(),
                    effects: raw(effects),
                    gain_db: *gain_db,
                    pan: *pan,
                    layout: unmap_layout(*layout),
                    to_main: *to_main,
                },
                ir::GraphNodeKind::Rack { effects, layout } => GraphNodeSpec::Rack {
                    effects: raw(effects),
                    layout: unmap_layout(*layout),
                },
                ir::GraphNodeKind::Split {
                    pre_amp,
                    post_amp,
                    amp_gain,
                    amp_pan,
                } => GraphNodeSpec::Split {
                    pre_amp: raw(pre_amp),
                    post_amp: raw(post_amp),
                    amp_gain: *amp_gain,
                    amp_pan: *amp_pan,
                },
                ir::GraphNodeKind::Mix { gain, pan } => GraphNodeSpec::Mix {
                    gain: *gain,
                    pan: *pan,
                },
                ir::GraphNodeKind::Output { bus_index, layout } => GraphNodeSpec::Output {
                    bus_index: *bus_index,
                    layout: unmap_layout(*layout),
                },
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
