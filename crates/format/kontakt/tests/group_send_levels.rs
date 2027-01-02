//! A controller bank drives one Send Levels insert, independent of the bus sends.
#![allow(clippy::expect_used, clippy::indexing_slicing)]
use kontra_engine::{Engine, Event, HostNote, Plan, Region, SampleTime, Timed, Zone, ir};
use kontra_format_kontakt::target_route;
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use std::sync::Arc;

const RATE: u32 = 44_100;

fn slot(kind: ir::EffectKind) -> Option<ir::Effect> {
    Some(ir::Effect {
        kind,
        bypass: false,
        output: 1.,
        dry: 0.,
    })
}

fn dc_plan() -> (Store, Plan) {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 12_000u64;
    let sample = store
        .load(
            &BlobKey {
                file: "cc_group_sends".into(),
                offset: 0,
                fmt,
            },
            Arc::new(MemSource::new(
                fmt,
                (0..frames).flat_map(|_| 0.125f32.to_le_bytes()).collect(),
            )),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("constant audio");
    let zone = Zone::new(
        Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        },
        60,
        RATE,
    );
    (store, Plan::new(vec![zone], 4))
}

fn start_note(plan: Plan, store: &Store) -> Engine {
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut block = [[0.; 2]; 256];
    engine.process(
        &mut block,
        &[Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: 1,
                    clap: false,
                },
                velocity: 1.,
                tune: 0.,
            },
        }],
    );
    engine
}

#[test]
fn group_send_levels_follow_cc_during_one_note_without_changing_dry_or_other_sends() {
    let (store, mut plan) = dc_plan();
    let group = &mut plan.groups[0];
    // Send 0 on insert 0 remains fixed. The four controllers target insert 2.
    group.inserts = vec![
        slot(ir::EffectKind::Sends([0.25, 0., 0., 0., 0., 0., 0., 0.])),
        None,
        slot(ir::EffectKind::Sends([
            0., 0.125, 0.25, 0.5, 1., 0., 0., 0.,
        ])),
    ];
    // Different return gains distinguish misrouting from a change in master volume.
    plan.sends = [1., 1., 0.75, 0.5, 0.375]
        .map(|v| slot(ir::EffectKind::Gain(v)))
        .to_vec();
    for i in 0..4u8 {
        let route = target_route(
            ir::Source::Controller(100 + i),
            &format!("sendLevel{}", i + 1),
            Some(2),
            1.,
        )
        .expect("controller with insert");
        assert_eq!(
            route.target,
            ir::ParamAddr::EffectParam {
                insert: 2,
                param: ir::EffectParam::SendLevel(i + 1)
            }
        );
        group.mods.push(ir::Mod {
            name: format!("CC_SEND_{i}"),
            slot: u16::from(i) + 16,
            target: 0,
            bypass: false,
            route,
        });
    }
    group.refresh_mod_mask();
    let mut engine = start_note(plan, &store);
    let mut block = [[0.; 2]; 256];
    let mut time = 256;
    let mut measure = |cc, value| {
        engine.process(
            &mut block,
            &[Timed {
                at: SampleTime(time),
                body: Event::midi1(0xb0, cc, value),
            }],
        );
        engine.process(&mut block, &[]);
        time += 512;
        block[255][0]
    };
    for cc in 101..=103 {
        measure(cc, 0);
    }
    let base = measure(100, 0);
    assert!(base > 0.01);
    for (cc, wet) in (100..=103).zip([0.125, 0.1875, 0.25, 0.375]) {
        for value in [127, 64, 0] {
            let got = measure(cc, value) / base;
            let expected = 1. + (wet / 1.25) * f32::from(value) / 127.;
            assert!(
                (got - expected).abs() < 0.001,
                "CC {cc}={value} got {got}, expected {expected}"
            );
        }
    }
}

#[test]
fn group_send_levels_use_shaped_start_and_inverted_partial_depth_without_compounding() {
    let (store, mut plan) = dc_plan();
    let group = &mut plan.groups[0];
    group.inserts = vec![slot(ir::EffectKind::Sends([
        0.5, 0., 0., 0., 0., 0., 0., 0.,
    ]))];
    // Wet return on the left only. The right channel measures the dry signal.
    plan.sends = vec![slot(ir::EffectKind::Matrix([[1., 0.], [0., 0.]]))];
    let source = ir::Source::ControllerFrom { cc: 103, start: 80 };
    let mut route = target_route(source, "sendLevel0", Some(0), -0.75).expect("inverted send");
    group.shapers.push(ir::Transfer {
        source,
        table: (0..128).map(|v| (v as f32 / 127.).powi(2)).collect(),
        smooth_s: 0.,
        stepped: false,
    });
    route.source = ir::Source::Shaped(0);
    group.mods.push(ir::Mod {
        name: "Send".into(),
        slot: 16,
        target: 0,
        bypass: false,
        route,
    });
    group.refresh_mod_mask();
    let mut engine = start_note(plan, &store);
    let mut block = [[0.; 2]; 256];
    let mut time = 256;
    // The initial value applies until the first incoming CC, including an explicit zero.
    for update in [
        None,
        Some(0),
        Some(127),
        Some(64),
        Some(64),
        Some(80),
        Some(0),
    ] {
        let events = update.map(|v| Timed {
            at: SampleTime(time),
            body: Event::midi1(0xb0, 103, v),
        });
        let x = f32::from(update.unwrap_or(80)) / 127.;
        let expected = 0.5 * (1. - 0.75 * x * x);
        for i in 0..4 {
            engine.process(&mut block, if i == 0 { events.as_slice() } else { &[] });
            time += 256;
            let [left, right] = block[255];
            assert!(right > 0.01);
            let gain = (left - right) / right;
            assert!(
                (gain - expected).abs() < 1e-4,
                "CC {update:?} block {i}: {gain} vs {expected}"
            );
        }
    }
}
