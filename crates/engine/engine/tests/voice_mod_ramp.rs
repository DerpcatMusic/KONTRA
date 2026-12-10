#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{Engine, Event, Group, Plan, Region, Timed, Zone};
use kontra_events::HostNote;
use kontra_ir as ir;
use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
use kontra_time::SampleTime;

fn make_ramp_sample(store: &mut Store, frames: usize) -> Arc<kontra_stream::Sample> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        // Linear ramp sample: s[n] = n / frames, so finite difference directly
        // measures the instantaneous playback step per frame.
        let v = (i as f32) / (frames as f32);
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    store
        .load_many_now(vec![LoadRequest {
            key: BlobKey {
                file: "<ramp>".into(),
                offset: 0,
                fmt,
            },
            source: Arc::new(MemSource::new(fmt, bytes)),
            frames: frames as u64,
            pin: std::iter::once(0..frames as u64).collect(),
        }])
        .into_iter()
        .next()
        .unwrap()
        .unwrap()
}

#[test]
fn engine_pitch_bend_uses_32_frame_linear_ramp_without_step_jump() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample = make_ramp_sample(&mut store, 8192);
    let mut zone = Zone::new(
        Region {
            sample,
            start: 0,
            end: 8192,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        60,
        48_000,
    );
    zone.keys = 60..=60;
    let mut group = Group::standard();
    group.mods.push(ir::Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute {
            span: 12.0,
            ..ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0)
        },
    });
    let mut plan = Plan::new(vec![zone], 8);
    plan.groups = vec![group];
    let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);

    let on = Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: -1,
                clap: true,
            },
            velocity: 0.8,
            tune: 0.0,
        },
    };
    let mut warmup = [[0.0f32; 2]; 64];
    engine.process(&mut warmup, &[on]);

    // Jump pitch bend from 0 to +12 semitones (step 1.0 -> 2.0) at frame 0.
    // Raw 14-bit pitch bend max = 16383 -> wheel = +1.0.
    let word0 = (0x20u32 << 24) | (0xE0u32 << 16) | 0x7F7F;
    let bend = Timed {
        at: SampleTime(0),
        body: Event::Ump([word0, 0]),
    };
    let mut buf = [[0.0f32; 2]; 64];
    engine.process(&mut buf, &[bend]);

    // Measure step per frame relative to the unbent baseline step.
    let baseline = f64::from(warmup[33][0] - warmup[32][0]);
    assert!(baseline > 0.0, "warmup must render non-zero ramp");
    let step_at = |k: usize| f64::from(buf[k + 1][0] - buf[k][0]) / baseline;
    let early = step_at(1);
    let mid = step_at(16);
    let settled = step_at(40);
    // With the old set_step(), early was ~2.0 (step jump); with a 32-frame ramp,
    // early is ~1.06, mid is ~1.53, settled is ~2.0.
    assert!(
        early < 1.25 && early > 0.95,
        "pitch must ramp smoothly from 1.0 rather than jumping (early={early})"
    );
    assert!(
        (mid - 1.5).abs() < 0.15,
        "pitch midpoint at frame 16 must be ~1.5 (mid={mid})"
    );
    assert!(
        (settled - 2.0).abs() < 0.05,
        "pitch after 32 frames must settle at 2.0 (settled={settled})"
    );
}
