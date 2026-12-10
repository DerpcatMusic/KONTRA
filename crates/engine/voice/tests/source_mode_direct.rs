#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
use kontra_voice::{Ahdsr, Lag, Region, Scratch, Voice, VoiceStart};

#[test]
fn voice_ramp_step_to_interpolates_linearly_over_32_frames() {
    const RATE: u32 = 48_000;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 4096usize;
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let v = (i as f32) / (frames as f32);
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let sample = store
        .load_many_now(vec![LoadRequest {
            key: BlobKey {
                file: "<ramp-direct>".into(),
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
        .unwrap();

    let region = Region {
        sample,
        start: 0,
        end: frames as u64,
        loops: None,
        mix: None,
        table: None,
        reverse: false,
    };
    let mut voice = Voice::allocate();
    let mut scratch = Scratch::allocate();
    let client = store.client();
    voice.start(VoiceStart {
        region,
        loop_shift: [0.0; 2],
        mix: None,
        read: None,
        oscillator: None,
        granular: None,
        step: 1.0,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [Lag::NONE; 4],
        envelope: Ahdsr::GATE,
        fade: None,
        speed: 1.0,
    });
    let mut pre = [[0.0f32; 2]; 16];
    voice.render(&mut scratch, &client, 0, &mut pre);
    voice.ramp_step_to(2.0, 32);
    let mut out = [[0.0f32; 2]; 48];
    voice.render(&mut scratch, &client, 16, &mut out);

    let step_at = |k: usize| f64::from(out[k + 1][0] - out[k][0]) * frames as f64;
    let s0 = step_at(0);
    let sm = step_at(16);
    let s1 = step_at(35);
    assert!((s0 - 1.0).abs() < 0.08, "s0={s0}");
    assert!((sm - 1.5).abs() < 0.08, "sm={sm}");
    assert!((s1 - 2.0).abs() < 0.04, "s1={s1}");
    let _ = RATE;
}
