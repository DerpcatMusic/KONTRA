//! Core voice playback, looping, envelopes, DFD streaming, step ramps, and silent-voice culling.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "integration tests assert loudly on fixture setup"
)]

use std::sync::Arc;

use crate::common::{FMT, ramp_region, render, start};
use kontra_stream::{
    BlobKey, Encoding, LoadRequest, MemSource, PAGE_FRAMES, SampleFmt, Store, StoreConfig,
};
use kontra_voice::{Ahdsr, FadeTarget, KeyUp, Lag, Loop, Region, Scratch, Voice, VoiceStart};

#[test]
fn unity_pitch_plays_the_sample_frame_for_frame() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut voice = Voice::allocate();
    voice.start(start(
        ramp_region(&mut store, 4096, 4096).unwrap(),
        1.0,
        Ahdsr::GATE,
    ));
    let out = render(&mut voice, &client, 1000);
    for (n, v) in out.iter().enumerate() {
        assert_eq!(*v, n as f32 / 65_536.0, "frame {n}");
    }
}

#[test]
fn an_octave_up_reads_every_second_frame_and_ends_twice_as_fast() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut voice = Voice::allocate();
    voice.start(start(
        ramp_region(&mut store, 2048, 2048).unwrap(),
        2.0,
        Ahdsr::GATE,
    ));
    let out = render(&mut voice, &client, 1100);
    assert_eq!(out[100], 200.0 / 65_536.0);
    assert!(!voice.is_active());
    assert!(out[1030..].iter().all(|v| *v == 0.0));
}

#[test]
fn a_page_not_in_memory_is_silent_and_the_cursor_keeps_time() {
    let mut store = Store::new(StoreConfig {
        request_capacity: 1,
        ..StoreConfig::DEFAULT
    })
    .unwrap();
    let client = store.client();
    let mut voice = Voice::allocate();
    voice.start(start(
        ramp_region(&mut store, 8 * PAGE_FRAMES, PAGE_FRAMES).unwrap(),
        1.0,
        Ahdsr::GATE,
    ));
    let mut out = vec![[0.0; 2]; 2 * PAGE_FRAMES as usize];
    voice.render(&mut Scratch::allocate(), &client, 0, &mut out);
    assert_eq!(out[10][0], 10.0 / 65_536.0);
    assert!(voice.missing_frames() > 0);
    // Late audio never shifts the timeline: the cursor is exactly where the clock is.
    assert_eq!(voice.position(), 2.0 * PAGE_FRAMES as f64);
}

#[test]
fn a_loop_sustains_past_the_sample_end() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.loops = Region::pack_loops([Loop {
        start: 500,
        end: 600,
        crossfade: 0,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 5000);
    assert!(voice.is_active());
    // Frame 4950 is 4450 past the loop start: 4450 % 100 = 50 → source frame 550.
    assert_eq!(out[4950], 550.0 / 65_536.0);
}

/// Kontakt's loop X-Fade: the last frames of the loop fade linearly into the
/// frames before its start, on every pass.
#[test]
fn a_loop_crossfade_blends_the_tail_into_the_audio_before_the_start() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.loops = Region::pack_loops([Loop {
        start: 500,
        end: 600,
        crossfade: 40,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 800);
    let frame = |n: f32| n / 65_536.0;
    assert_eq!(out[559], frame(559.0), "before the fade");
    // Halfway through the fade: half of 580, half of 580 - 100.
    assert_eq!(out[580], frame(530.0));
    assert_eq!(out[680], frame(530.0), "every pass");
    assert_eq!(
        out[600],
        frame(500.0),
        "the wrap continues where the fade ended"
    );
}

#[test]
fn reverse_plays_from_the_end() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.reverse = true;
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 10);
    assert_eq!(out[0], 999.0 / 65_536.0);
    assert_eq!(out[9], 990.0 / 65_536.0);
}

/// Frames read ahead do not outlive a change of direction.
#[test]
fn turning_around_drops_what_was_read_ahead() -> std::io::Result<()> {
    let mut store = Store::new(StoreConfig::DEFAULT)?;
    let client = store.client();
    let frames = 4096u64;
    for step in [1.0, 0.5] {
        let mut voice = Voice::allocate();
        voice.start(start(
            ramp_region(&mut store, frames, frames)?,
            step,
            Ahdsr::GATE,
        ));
        render(&mut voice, &client, 1024);
        voice.set_reverse(true);
        let from = voice.position();
        for (i, got) in render(&mut voice, &client, 256).into_iter().enumerate() {
            let frame = (frames - 1) as f64 - from - step * i as f64;
            let want = (frame / 65_536.0) as f32;
            assert!(
                (got - want).abs() < 1e-6,
                "step {step}, {i}: {got} for {want}"
            );
        }
    }
    Ok(())
}

#[test]
fn release_ends_the_voice() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.loops = Region::pack_loops([Loop {
        start: 0,
        end: 1000,
        crossfade: 0,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(
        region,
        1.0,
        Ahdsr {
            release: 256,
            ..Ahdsr::GATE
        },
    ));
    render(&mut voice, &client, 256);
    voice.release();
    render(&mut voice, &client, 4096);
    assert!(!voice.is_active());
}

/// A 1000-frame ramp region with `loops`, rendered `frames` long.
fn looped_output(store: &mut Store, loops: Vec<Loop>, frames: usize) -> std::io::Result<Vec<f32>> {
    let client = store.client();
    let mut region = ramp_region(store, 1000, 1000)?;
    region.loops = Region::pack_loops(loops);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    Ok(render(&mut voice, &client, frames))
}

/// Source frame `n` as the ramp reads it.
fn at(n: u32) -> f32 {
    n as f32 / 65_536.0
}

#[test]
fn loops_play_in_sequence() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let out = looped_output(
        &mut store,
        vec![
            Loop {
                start: 100,
                end: 200,
                count: 2,
                ..Loop::default()
            },
            Loop {
                start: 300,
                end: 400,
                count: 2,
                ..Loop::default()
            },
        ],
        700,
    )
    .unwrap();
    assert_eq!(out[150], at(150), "first pass to the first loop's end");
    // One repeat of 100..200, then on to the second loop's end at 400.
    assert_eq!(out[200], at(100), "repeat of the first loop");
    assert_eq!(out[299], at(199));
    assert_eq!(
        out[300],
        at(200),
        "after the first loop, forward to the second"
    );
    assert_eq!(
        out[500],
        at(300),
        "second loop's repeat starts at its arrival"
    );
    assert_eq!(out[600], at(400), "then forward to the region's end");
}

#[test]
fn a_counted_loop_repeats_that_many_times() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let out = looped_output(
        &mut store,
        vec![Loop {
            start: 100,
            end: 200,
            count: 3,
            ..Loop::default()
        }],
        500,
    )
    .unwrap();
    assert_eq!(out[199], at(199));
    assert_eq!(out[200], at(100), "first repeat");
    assert_eq!(out[300], at(100), "second repeat");
    assert_eq!(out[400], at(200), "then plays on past the loop");
}

#[test]
fn an_alternating_loop_plays_backward_on_each_turn() {
    // Body 100..110: a turn runs 108 down to 101, then 100 up to 109, and the
    // loop's end frame 109 is not repeated (docs/ALTERNATING_LOOPS.md).
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let out = looped_output(
        &mut store,
        vec![Loop {
            start: 100,
            end: 110,
            count: 2,
            alternating: true,
            ..Loop::default()
        }],
        130,
    )
    .unwrap();
    assert_eq!(out[109], at(109), "the forward arrival");
    assert_eq!(out[110], at(108), "backward after the arrival");
    assert_eq!(out[117], at(101));
    assert_eq!(out[118], at(100), "forward again from the start");
    assert_eq!(out[127], at(109));
    assert_eq!(
        out[128],
        at(110),
        "forward past the loop when the turn count ends"
    );
}

#[test]
fn an_until_release_loop_repeats_until_release_then_plays_on() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.loops = Region::pack_loops([Loop {
        start: 100,
        end: 200,
        until_release: true,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(
        region,
        1.0,
        Ahdsr {
            // Long enough that the release fade is far under the tolerance below.
            release: 1_000_000,
            ..Ahdsr::GATE
        },
    ));
    let mut out = vec![[0.0; 2]; 1400];
    voice.render(&mut Scratch::allocate(), &client, 0, &mut out[..500]);
    voice.release();
    voice.render(&mut Scratch::allocate(), &client, 500, &mut out[500..]);
    let out: Vec<f32> = out.iter().map(|f| f[0]).collect();
    // Values are checked to 0.2%: the release fade scales them slightly.
    let near = |got: f32, want: f32| assert!((got - want).abs() <= want * 0.002, "{got} vs {want}");
    near(out[450], at(150));
    // The repeat in progress at 500 is the last one: it ends at 500, then 200 on.
    near(out[499], at(199));
    near(out[500], at(200));
    near(out[600], at(300));
}

#[cfg(feature = "trace")]
#[test]
fn trace_peak_is_isolated_from_existing_mix_and_resets_each_render() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut voice = Voice::allocate();
    voice.start(start(
        ramp_region(&mut store, 4096, 4096).unwrap(),
        1.0,
        Ahdsr::GATE,
    ));
    let mut block = [[1.0; 2]; 128];
    voice.render(&mut Scratch::allocate(), &client, 0, &mut block);
    let expected = 127.0 / 65_536.0;
    assert!((voice.last_peak() - expected).abs() < 1e-7);
    let mut next = [[0.0; 2]; 128];
    voice.render(&mut Scratch::allocate(), &client, 128, &mut next);
    assert!((voice.last_peak() - 255.0 / 65_536.0).abs() < 1e-7);
}

#[cfg(feature = "trace")]
#[test]
fn offline_render_waits_for_the_interpolation_page_at_the_preload_boundary() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 4096, 1024).unwrap();
    region.start = 896;
    let mut voice = Voice::allocate();
    voice.set_render_mode(kontra_voice::RenderMode::Offline);
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let mut out = [[0.0; 2]; 128];
    voice.render(&mut Scratch::allocate(), &client, 0, &mut out);
    assert_eq!(voice.offline_wait_timeouts(), 0);
    assert_eq!(voice.missing_frames(), 0);
    for (n, frame) in out.iter().enumerate() {
        assert_eq!(frame[0], (896 + n) as f32 / 65_536.0, "frame {n}");
    }
}

#[cfg(feature = "trace")]
#[test]
fn offline_wait_reports_a_failed_page_as_missing() {
    struct FailingSource;
    impl kontra_stream::Source for FailingSource {
        fn read(&self, _first: u64, _out: &mut [u8]) -> std::io::Result<()> {
            Err(std::io::ErrorKind::UnexpectedEof.into())
        }
    }
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let key = BlobKey {
        file: "failing-source".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(&key, Arc::new(FailingSource), 4096, &[])
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: 4096,
        loops: Default::default(),
        reverse: false,
    };
    let mut voice = Voice::allocate();
    voice.set_render_mode(kontra_voice::RenderMode::Offline);
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let mut out = [[0.0; 2]; 128];
    voice.render(&mut Scratch::allocate(), &client, 0, &mut out);
    assert!(voice.missing_frames() > 0);
    assert!(client.stats().read_errors > 0);
}

/// Key-up, then a steal: the voice ends, counted as ending once, and keeps
/// the frame it began releasing (its modulators' age).
#[test]
fn a_released_voice_that_is_stolen_keeps_its_release_time() {
    let mut voice = Voice::allocate();
    voice.key_up(10, KeyUp::Release);
    assert!(voice.is_released());
    assert!(voice.fade(FadeTarget::End, 4));
    assert!(
        !voice.fade(FadeTarget::End, 2),
        "a second fade is not a second end"
    );
    assert!(voice.is_ending() && !voice.is_released());
    assert_eq!(voice.released_at(), Some(10));
}

#[test]
fn starting_inside_a_loop_plays_to_loop_end_and_wraps() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.start = 550;
    region.loops = kontra_voice::Region::pack_loops(vec![Loop {
        start: 500,
        end: 600,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 200);
    assert_eq!(out[0], at(550));
    assert_eq!(out[49], at(599));
    assert_eq!(out[50], at(500), "wrapped to loop start");
    assert_eq!(out[149], at(599));
    assert_eq!(out[150], at(500), "second wrap");
}

#[test]
fn finite_loop_count_is_total_passes() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // count = 1: one pass through 100..200 (0 wraps), continues past 200.
    let one = looped_output(
        &mut store,
        vec![Loop {
            start: 100,
            end: 200,
            count: 1,
            ..Loop::default()
        }],
        300,
    )
    .unwrap();
    assert_eq!(one[199], at(199));
    assert_eq!(one[200], at(200), "count=1 exits without wrapping");

    // count = 2: two passes through 100..200 (1 wrap), then continues past 200.
    let two = looped_output(
        &mut store,
        vec![Loop {
            start: 100,
            end: 200,
            count: 2,
            ..Loop::default()
        }],
        400,
    )
    .unwrap();
    assert_eq!(two[200], at(100), "count=2 wraps once");
    assert_eq!(two[300], at(200), "count=2 exits after second pass");
}

#[test]
fn reverse_loops_crossfade_and_start_inside_loop() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();

    // Reverse forward loop 500..600 in a 1000-frame sample: plays 999..500,
    // then wraps back to 599..500.
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.reverse = true;
    region.loops = kontra_voice::Region::pack_loops(vec![Loop {
        start: 500,
        end: 600,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 700);
    assert_eq!(out[0], at(999));
    assert_eq!(out[499], at(500));
    assert_eq!(out[500], at(599), "reverse loop wrapped to physical 599");
    assert_eq!(out[599], at(500));
    assert_eq!(out[600], at(599));

    // Reverse alternating loop: 999..500, then bounces 501..598, then 599..500.
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.reverse = true;
    region.loops = kontra_voice::Region::pack_loops(vec![Loop {
        start: 500,
        end: 600,
        alternating: true,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 700);
    assert_eq!(out[499], at(500));
    assert_eq!(out[500], at(501), "reverse alternating bounces up");
    assert_eq!(out[597], at(598));
    assert_eq!(out[598], at(599));
    assert_eq!(out[599], at(598));

    // Reverse loop with crossfade 40: near physical 500 (logical 480 = physical 519),
    // blends half of 519 with half of 619 (= 569).
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.reverse = true;
    region.loops = kontra_voice::Region::pack_loops(vec![Loop {
        start: 500,
        end: 600,
        crossfade: 40,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 620);
    assert_eq!(out[459], at(540), "before reverse crossfade");
    assert!(
        (out[480] - at(569)).abs() < 1e-6,
        "halfway fade: {}",
        out[480] * 65_536.0
    );
    assert_eq!(out[500], at(599), "wrapped seamlessly");

    // Reverse start inside loop (region.end = 550): plays 549..500, wraps to 599.
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.reverse = true;
    region.end = 550;
    region.loops = kontra_voice::Region::pack_loops(vec![Loop {
        start: 500,
        end: 600,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let out = render(&mut voice, &client, 160);
    assert_eq!(out[0], at(549));
    assert_eq!(out[49], at(500));
    assert_eq!(out[50], at(599));
}

#[test]
fn tuned_loop_applies_ratio_on_repeats_and_is_block_size_invariant() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let make = |store: &mut Store| {
        let mut region = ramp_region(store, 1000, 1000).unwrap();
        region.loops = kontra_voice::Region::pack_loops(vec![Loop {
            start: 500,
            end: 600,
            tune_ratio: 2.0,
            ..Loop::default()
        }]);
        region
    };
    let run_block = |region: Region, block: usize, ramp: bool| -> Vec<f32> {
        let mut voice = Voice::allocate();
        voice.start(start(region, 1.0, Ahdsr::GATE));
        if ramp {
            voice.set_step_ramp(1.0, 2.0, 600);
        }
        let mut out = vec![[0.0; 2]; 768];
        let mut scratch = Scratch::allocate();
        let mut done = 0;
        while done < out.len() {
            let take = block.min(out.len() - done);
            voice.render(
                &mut scratch,
                &client,
                done as u64,
                &mut out[done..done + take],
            );
            done += take;
        }
        out.iter().map(|f| f[0]).collect()
    };
    let region = make(&mut store);
    let reference = run_block(region.clone(), 128, false);
    // Initial pass (0..600) steps at 1.0; repeats (600+) step at 2.0.
    // Past the anti-aliased loop-wrap discontinuity, the band-limited sinc
    // tracks the linear ramp at exactly 2 source frames per output frame.
    assert_eq!(reference[100], at(100));
    assert_eq!(reference[599], at(599));
    assert!(
        (reference[605] - at(510)).abs() < 1e-5,
        "{}",
        reference[605]
    );
    assert!(
        (reference[606] - at(512)).abs() < 1e-5,
        "{}",
        reference[606]
    );
    assert!(
        (reference[607] - at(514)).abs() < 1e-5,
        "{}",
        reference[607]
    );
    for block in [1, 32, 97] {
        let got = run_block(region.clone(), block, false);
        for (i, (a, b)) in reference.iter().zip(&got).enumerate() {
            assert!((a - b).abs() < 1e-5, "block {block} frame {i}: {a} vs {b}");
        }
    }
    // A one-frame render checks loop tuning at each cursor, independently
    // of the chunk bound. Here the pitch glide crosses the first wrap.
    let per_frame = run_block(region.clone(), 1, true);
    for block in [32, 97, 128, 512] {
        let got = run_block(region.clone(), block, true);
        assert_eq!(got, per_frame, "pitch glide differs at block {block}");
    }
}

#[test]
fn forced_release_ends_a_voice_whose_one_shot_ignores_key_up() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut voice = Voice::allocate();
    let mut region = ramp_region(&mut store, 4096, 4096).unwrap();
    region.start = 512;
    voice.start(start(
        region,
        1.0,
        Ahdsr {
            hold: 1024,
            decay: 512,
            release: 64,
            one_shot: true,
            ..Ahdsr::GATE
        },
    ));
    voice.key_up(0, kontra_voice::KeyUp::Release);
    assert_eq!(voice.envelope_stage(), "hold");
    assert!(voice.end_by_release(0));
    assert_eq!(voice.envelope_stage(), "release");
    let out = render(&mut voice, &client, 64);
    assert!(out[0] > 0.0);
    assert_eq!(out[63], 0.0);
    assert!(!voice.is_active());
}

#[test]
fn until_release_released_mid_crossfade_finishes_wrap_without_click() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let mut region = ramp_region(&mut store, 1000, 1000).unwrap();
    region.loops = kontra_voice::Region::pack_loops(vec![Loop {
        start: 500,
        end: 600,
        crossfade: 40,
        until_release: true,
        ..Loop::default()
    }]);
    let mut voice = Voice::allocate();
    voice.start(start(
        region,
        1.0,
        Ahdsr {
            release: 1000,
            ..Ahdsr::GATE
        },
    ));
    let mut out = vec![[0.0; 2]; 800];
    let mut scratch = Scratch::allocate();
    // Render up to frame 580 (halfway into crossfade 560..600), then release.
    voice.render(&mut scratch, &client, 0, &mut out[..580]);
    voice.release();
    voice.render(&mut scratch, &client, 580, &mut out[580..]);
    // Frame 580 must continue the active wrap crossfade (NOT jump back to unblended 580).
    let raw_580 = out[580][0] / (1.0 - 1.0 / 1000.0);
    assert!(
        (raw_580 - at(530)).abs() < 2e-4,
        "frame 580 should be blended (~530), got {}",
        raw_580 * 65_536.0
    );
    // Wraps to 500 at frame 600, then exits cleanly at frame 700 into 600..1000.
    let raw_600 = out[600][0] / (1.0 - 21.0 / 1000.0);
    assert!(
        (raw_600 - at(500)).abs() < 2e-4,
        "frame 600 should wrap to 500, got {}",
        raw_600 * 65_536.0
    );
    let raw_700 = out[700][0] / (1.0 - 121.0 / 1000.0);
    assert!(
        (raw_700 - at(600)).abs() < 2e-4,
        "frame 700 should exit past loop to 600, got {}",
        raw_700 * 65_536.0
    );
}

#[test]
fn silent_tail_culls_releasing_voice_but_not_held_voice() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let frames = 48_000u64;
    let bytes = vec![0u8; frames as usize * 4];
    let key = BlobKey {
        file: "silence".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let mut voice = Voice::allocate();
    voice.start(start(
        region,
        1.0,
        Ahdsr {
            release: 48_000 * 10,
            release_shape: -0.99,
            ..Ahdsr::GATE
        },
    ));
    // Held voice stays alive even through >512 silent frames.
    render(&mut voice, &client, 1024);
    assert!(voice.is_active(), "held silent voice must not be culled");
    // Once released with a steep exponential decay, the voice culls early once
    // its envelope gain itself drops below -120 dBFS (long before 10 seconds).
    voice.release();
    render(&mut voice, &client, 48_000 * 3);
    assert!(
        !voice.is_active(),
        "ultra-long exponential release tail should cull early once gain < -120 dBFS"
    );
}

#[test]
fn ending_fade_with_moving_gain_and_lag_matches_single_frame_playback() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let region = crate::common::stereo_tone_region(&mut store, 4096, 4096, vec![]).unwrap();
    for rate in [44_100, 48_000, 192_000] {
        for moving in [false, true] {
            let run = |block| {
                let mut voice = Voice::allocate();
                voice.set_sample_rate(rate);
                voice.start(start(
                    region.clone(),
                    1.,
                    Ahdsr {
                        release: 512,
                        release_shape: -2.2,
                        ..Ahdsr::GATE
                    },
                ));
                voice.release();
                voice.set_gain([[0.35, 0.], [0., 0.7]]);
                if moving {
                    voice.set_lag([Lag::new(0.25, 4., rate); kontra_voice::LAGS]);
                }
                voice.fade(FadeTarget::End, 131);
                let mut scratch = Scratch::allocate();
                let mut out = vec![[0.; 2]; 4096];
                for (i, dst) in out.chunks_mut(block).enumerate() {
                    voice.render(&mut scratch, &client, (i * block) as u64, dst);
                }
                assert!(!voice.is_active());
                assert_ne!(out[129], [0.; 2]);
                assert!(out[130..].iter().all(|s| *s == [0.; 2]));
                out
            };
            let reference = run(1);
            for block in [64, 128, 4096] {
                assert_eq!(
                    run(block),
                    reference,
                    "rate={rate} moving={moving} block={block}"
                );
            }
        }
    }
}

#[test]
fn releasing_voice_survives_quiet_gap_during_fade_out_and_release() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let sr = 44_100usize;
    let total_frames = sr * 3; // 3 seconds: 0.3s 440Hz sine + 0.2s digital silence repeating
    let mut samples = Vec::with_capacity(total_frames * 4);
    for i in 0..total_frames {
        let phase_in_half_sec = i % (sr / 2);
        let v = if phase_in_half_sec < (sr * 3) / 10 {
            0.25 * (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin()
        } else {
            0.0
        };
        samples.extend_from_slice(&v.to_le_bytes());
    }
    let key = BlobKey {
        file: "gapped-beeps-1655".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, samples)),
            total_frames as u64,
            std::slice::from_ref(&(0..total_frames as u64)),
        )
        .unwrap();

    // Case 1: fade_out(..., 2s, stop=1) across multiple 0.2s silence gaps.
    let region_fade = Region {
        mix: None,
        table: None,
        sample: Arc::clone(&sample),
        start: 0,
        end: total_frames as u64,
        loops: Default::default(),
        reverse: false,
    };
    let mut voice_fade = Voice::allocate();
    voice_fade.start(start(region_fade, 1.0, Ahdsr::GATE));
    let _ = render(&mut voice_fade, &client, (sr * 6) / 10); // 0.6s
    voice_fade.fade(FadeTarget::End, (sr * 2) as u32); // 2.0s stopping fade
    let after_fade_start = render(&mut voice_fade, &client, sr * 2);
    // At t = 1.1s (0.5s after fade start, after the 0.8s..1.0s digital silence gap),
    // the next beep MUST still play!
    let beep_after_gap = &after_fade_start[(sr * 45) / 100..(sr * 65) / 100];
    let peak_after_gap = beep_after_gap
        .iter()
        .map(|f| f.abs())
        .fold(0.0f32, f32::max);
    assert!(
        peak_after_gap > 0.05,
        "stopping fade must survive 0.2s digital-silence gaps: peak_after_gap={peak_after_gap}"
    );
    assert!(
        !voice_fade.is_active(),
        "stopping fade must still terminate cleanly when the fade completes"
    );

    // Case 2: long linear release across multiple 0.2s silence gaps (with PostAmp FX too).
    let region_rel = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: total_frames as u64,
        loops: Default::default(),
        reverse: false,
    };
    let mut voice_rel = Voice::allocate();
    voice_rel.start(start(
        region_rel,
        1.0,
        Ahdsr {
            release: (sr * 2) as u32,
            ..Ahdsr::GATE
        },
    ));
    let _ = render(&mut voice_rel, &client, (sr * 6) / 10);
    voice_rel.release();
    let mut scratch = Scratch::allocate();
    let mut after_rel = vec![[0.0f32; 2]; sr * 2 + 256];
    let mut now = ((sr * 6) / 10) as u64;
    for chunk in after_rel.chunks_mut(256) {
        voice_rel.render_through_stages(&mut scratch, &client, now, chunk, |stage, buf| {
            if stage == kontra_voice::VoiceStage::PostAmp {
                let _ = buf;
            }
        });
        now += chunk.len() as u64;
    }
    let rel_peak = after_rel[(sr * 45) / 100..(sr * 65) / 100]
        .iter()
        .map(|f| f[0].abs())
        .fold(0.0f32, f32::max);
    assert!(
        rel_peak > 0.05,
        "releasing voice with post-amp stage must survive 0.2s silence gap: rel_peak={rel_peak}"
    );
    assert!(
        !voice_rel.is_active(),
        "releasing voice must still finish cleanly when its release envelope ends"
    );
}

#[test]
fn upward_pitch_shift_suppresses_aliasing_above_nyquist() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let frames = 32_768u64;
    let rate = 48_000.0f64;

    let render_sine = |store: &mut Store, tag: &str, freq_hz: f64, step: f64| -> Vec<f32> {
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|n| {
                let s = (std::f64::consts::TAU * freq_hz * n as f64 / rate).sin() as f32;
                s.to_le_bytes()
            })
            .collect();
        let key = BlobKey {
            file: tag.into(),
            offset: 0,
            fmt: FMT,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(FMT, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        };
        let mut voice = Voice::allocate();
        voice.start(start(region, step, Ahdsr::GATE));
        render(&mut voice, &client, 2048)
    };

    // Steady-state RMS over interior frames (avoiding startup/ending edge effects).
    let rms = |buf: &[f32]| -> f32 {
        let slice = &buf[64..1984];
        (slice.iter().map(|x| x * x).sum::<f32>() / slice.len() as f32).sqrt()
    };

    // 18 kHz shifted up +1 octave (step = 2.0) exceeds Nyquist (36 kHz > 24 kHz)
    // and would fold to 12 kHz at ~0 dB under unfiltered Hermite.
    let aliased = render_sine(&mut store, "sine_18k", 18_000.0, 2.0);
    let alias_db = 20.0 * rms(&aliased).max(1e-10).log10() - 20.0 * (0.5f32.sqrt()).log10();
    assert!(
        alias_db < -50.0,
        "18 kHz tone shifted +1 oct should be attenuated >50 dB, got {alias_db:.1} dB"
    );

    // At step 16 the tap radius is capped, but a 2 kHz input still
    // becomes an out-of-band 32 kHz tone rather than a passband tone.
    let capped = render_sine(&mut store, "sine_2k_capped", 2_000.0, 16.0);
    assert!(rms(&capped) < 0.08, "capped filter leaked the 2 kHz tone");

    // 2 kHz shifted up +1 octave -> 4 kHz stays in passband within 0.2 dB.
    let passband = render_sine(&mut store, "sine_2k", 2_000.0, 2.0);
    let pass_db = 20.0 * rms(&passband).max(1e-10).log10() - 20.0 * (0.5f32.sqrt()).log10();
    assert!(
        pass_db.abs() < 0.2,
        "2 kHz tone shifted +1 oct should stay flat in passband, got {pass_db:.3} dB"
    );
}

#[test]
fn gain_smoothing_is_sample_rate_invariant() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let frames = 4096u64;
    let bytes: Vec<u8> = (0..frames).flat_map(|_| 1.0f32.to_le_bytes()).collect();
    let key = BlobKey {
        file: "dc_smooth".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };

    let gain_after_1ms = |rate: u32| -> f32 {
        let mut voice = Voice::allocate();
        voice.set_sample_rate(rate);
        let mut vs = start(region.clone(), 1.0, Ahdsr::GATE);
        vs.gain = [[0.0; 2]; 2];
        voice.start(vs);
        voice.set_gain([[1.0, 0.0], [0.0, 1.0]]);
        let n = (rate / 1000) as usize;
        let out = render(&mut voice, &client, n);
        out[n - 1]
    };

    let at_48k = gain_after_1ms(48_000);
    let at_96k = gain_after_1ms(96_000);
    let at_192k = gain_after_1ms(192_000);
    // 1 - e^-1 ≈ 0.6321 across all sample rates.
    let target = 1.0 - (-1.0f32).exp();
    for (rate, got) in [(48_000, at_48k), (96_000, at_96k), (192_000, at_192k)] {
        assert!(
            (got - target).abs() < 0.02,
            "rate {rate}: gain at 1 ms = {got:.4} vs {target:.4}"
        );
    }
    assert!(
        (at_48k - at_192k).abs() < 0.01,
        "48k ({at_48k:.4}) and 192k ({at_192k:.4}) diverged"
    );
}

#[test]
fn live_voice_never_stalls_when_heads_are_pending() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    store.defer_heads(true);
    let frames = 4096u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|n| (n as f32 / 65_536.0).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "deferred_head".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    assert!(sample.heads_pending(), "head load should be deferred");
    let client = store.client();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let mut voice = Voice::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));
    let mut out = [[0.0; 2]; 128];
    voice.render(&mut Scratch::allocate(), &client, 0, &mut out);
    // Cursor MUST advance immediately by 128 frames instead of stalling at 0!
    assert_eq!(voice.position(), 128.0);
    // A background prefetch can arrive during render, so misses are not asserted.
}

#[test]
fn rapid_retrigger_preserves_envelope_continuity_without_step_click() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let frames = 4096u64;
    let bytes: Vec<u8> = (0..frames).flat_map(|_| 1.0_f32.to_le_bytes()).collect();
    let key = BlobKey {
        file: "const_retrigger".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let client = store.client();
    let env = Ahdsr {
        attack: 32,
        decay: 32,
        sustain: 0.6,
        release: 64,
        ..Ahdsr::GATE
    };
    let mut voice = Voice::allocate();
    let mut scratch = Scratch::allocate();
    voice.start(start(region.clone(), 1.0, env));
    let mut first = [[0.0; 2]; 80];
    voice.render(&mut scratch, &client, 0, &mut first);
    let tail_before = first[79][0];
    assert!(
        (tail_before - 0.6).abs() < 0.05,
        "tail_before={tail_before}"
    );

    // Rapid repeated note retriggers mid-sustain: must ramp smoothly from ~0.6
    // toward 1.0 without dropping to 0.0 (no click).
    voice.retrigger(start(region, 1.0, env));
    let mut second = [[0.0; 2]; 40];
    voice.render(&mut scratch, &client, 80, &mut second);
    let head_after = second[0][0];
    assert!(
        head_after >= tail_before - 1e-4 && (head_after - tail_before) < 0.05,
        "step click on rapid retrigger: {tail_before} -> {head_after}"
    );
    assert!(
        (second[31][0] - 1.0).abs() < 0.02,
        "retriggered attack should reach peak: {}",
        second[31][0]
    );
}

#[test]
fn dfd_missing_frames_recovery_fades_in_without_step_click_n3() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let frames = 16_384u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|_| [0.8f32.to_le_bytes(), 0.8f32.to_le_bytes()])
        .flatten()
        .collect();
    let key = BlobKey {
        file: "dfd_missing_declick".into(),
        offset: 0,
        fmt: FMT,
    };
    // Load with ZERO pinned ranges so initial read misses and outputs zeros!
    let sample = store
        .load(&key, Arc::new(MemSource::new(FMT, bytes)), frames, &[])
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample: Arc::clone(&sample),
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let client = store.client();
    let mut voice = Voice::allocate();
    voice.set_sample_rate(48_000);
    let mut scratch = Scratch::allocate();
    voice.start(start(region, 1.0, Ahdsr::GATE));

    // Render first 64 frames before DFD page is resident -> missing_frames > 0, audio = 0.0.
    let mut out = Vec::new();
    let mut blk = [[0.0f32; 2]; 64];
    voice.render(&mut scratch, &client, 0, &mut blk);
    out.extend_from_slice(&blk);
    assert!(
        voice.missing_frames() > 0,
        "expected unresident DFD page to report missing frames"
    );

    // Wait for the background DFD scheduler to stream the requested page in,
    // then render until audio recovers to full level (0.8).
    let mut recovered = false;
    for b in 1..200u64 {
        if !recovered {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        blk.fill([0.0; 2]);
        voice.render(&mut scratch, &client, b * 64, &mut blk);
        out.extend_from_slice(&blk);
        if blk[63][0] > 0.75 {
            recovered = true;
            break;
        }
    }
    assert!(recovered, "expected DFD page to become resident and play");
    // Verify smooth half-cosine recovery: max sample-to-sample step must be tiny
    // (nowhere near the 0.8 full-scale snap click!).
    let max_step = out
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_step < 0.03,
        "DFD missing->resident recovery snapped with click: max_step={max_step}"
    );
}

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

mod silent_culling {
    use std::sync::Arc;

    use crate::common::{STEREO_FMT as FMT, stereo_tone_region as region};
    use kontra_stream::{BlobKey, PAGE_FRAMES, Store, StoreConfig, StreamClient};
    use kontra_voice::{Ahdsr, Gain, Lag, Loop, Region, Scratch, Voice, VoiceStart};

    const UNITY: Gain = [[0.8, 0.1], [0.2, 0.7]];
    const ZERO: Gain = [[0.0; 2]; 2];

    fn voice(region: Region, step: f64, gain: Gain, envelope: Ahdsr) -> Voice {
        let mut voice = Voice::allocate();
        voice.start(VoiceStart {
            speed: 1.0,
            region,
            loop_shift: [0.0; 2],
            mix: None,
            read: None,
            oscillator: None,
            granular: None,
            step,
            gain,
            lag: [Lag::NONE; kontra_voice::LAGS],
            envelope,
            fade: None,
        });
        voice
    }

    /// What a block of one voice leaves behind: its output, whether it still
    /// plays, and where its cursor is.
    type Trace = Vec<(Vec<f32>, bool, u64)>;

    /// Renders `blocks` blocks of 128 frames; before block `b`, `at(b, voice)`
    /// changes the voice (gain, release).
    fn play(
        mut voice: Voice,
        client: &StreamClient,
        full: bool,
        blocks: usize,
        at: impl Fn(usize, &mut Voice),
    ) -> Trace {
        let mut scratch = Scratch::allocate();
        (0..blocks)
            .map(|b| {
                at(b, &mut voice);
                let mut out = vec![[0.0f32; 2]; 128];
                let now = (b * 128) as u64;
                if full {
                    voice.render_through_stages(&mut scratch, client, now, &mut out, |_, _| {});
                } else {
                    voice.render(&mut scratch, client, now, &mut out);
                }
                let values = out.as_flattened().to_vec();
                (values, voice.is_active(), voice.position().to_bits())
            })
            .collect()
    }

    fn same(
        store: &mut Store,
        step: f64,
        loops: Vec<Loop>,
        envelope: Ahdsr,
        blocks: usize,
        at: impl Fn(usize, &mut Voice) + Copy,
    ) -> std::io::Result<()> {
        let client = store.client();
        let skip = play(
            voice(
                region(store, 20_000, 20_000, loops.clone())?,
                step,
                ZERO,
                envelope,
            ),
            &client,
            false,
            blocks,
            at,
        );
        let full = play(
            voice(region(store, 20_000, 20_000, loops)?, step, ZERO, envelope),
            &client,
            true,
            blocks,
            at,
        );
        for (b, (s, f)) in skip.iter().zip(&full).enumerate() {
            assert_eq!((s.1, s.2), (f.1, f.2), "block {b}");
            let worst =
                s.0.iter()
                    .zip(&f.0)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f32::max);
            assert!(worst <= 1e-6, "block {b}: off by {worst}");
        }
        Ok(())
    }

    fn crossfaded_loop() -> Vec<Loop> {
        vec![Loop {
            start: 3000,
            end: 4100,
            crossfade: 300,
            ..Loop::default()
        }]
    }

    #[test]
    fn gain_coming_back_up_plays_what_full_rendering_plays() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // Silent, audible, silent again, audible: a crossfade layer moving.
        let at = |b: usize, v: &mut Voice| match b {
            7 | 31 => v.set_gain(UNITY),
            19 => v.set_gain(ZERO),
            _ => {}
        };
        for step in [1.0, 0.9187, 1.31] {
            same(&mut store, step, crossfaded_loop(), Ahdsr::GATE, 60, at).unwrap();
        }
    }

    #[test]
    fn an_envelope_rising_under_zero_gain_resumes_at_its_level() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let envelope = Ahdsr {
            attack: 3000,
            decay: 2000,
            sustain: 0.6,
            attack_shape: 1.5,
            ..Ahdsr::GATE
        };
        let at = |b: usize, v: &mut Voice| {
            if b == 13 {
                v.set_gain(UNITY);
            }
        };
        same(&mut store, 0.9187, Vec::new(), envelope, 50, at).unwrap();
    }

    #[test]
    fn a_silent_voice_crosses_loops_and_resumes_mid_crossfade() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // Silent through several loop passes, audible inside a crossfade.
        for wake in [40, 47, 55] {
            let at = move |b: usize, v: &mut Voice| {
                if b == wake {
                    v.set_gain(UNITY);
                }
            };
            same(&mut store, 1.0, crossfaded_loop(), Ahdsr::GATE, 80, at).unwrap();
            same(&mut store, 1.31, crossfaded_loop(), Ahdsr::GATE, 80, at).unwrap();
        }
    }

    #[test]
    fn a_silent_voice_releases_and_ends_at_the_same_frame() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let envelope = Ahdsr {
            release: 700,
            ..Ahdsr::GATE
        };
        // Released while silent (looped), and released while silent near the
        // sample's end (unlooped): both end on the same block, same cursor.
        let at = |b: usize, v: &mut Voice| {
            if b == 20 {
                v.release();
            }
        };
        same(&mut store, 1.0, crossfaded_loop(), envelope, 40, at).unwrap();
        same(&mut store, 1.31, Vec::new(), envelope, 160, |_, _| {}).unwrap();
    }

    #[test]
    fn a_silent_voice_stays_active_and_counts_as_playing() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let trace = play(
            voice(
                region(&mut store, 20_000, 20_000, crossfaded_loop()).unwrap(),
                1.0,
                ZERO,
                Ahdsr::GATE,
            ),
            &client,
            false,
            100,
            |_, _| {},
        );
        assert!(
            trace
                .iter()
                .all(|(values, active, _)| *active && values.iter().all(|&v| v == 0.0))
        );
    }

    const MUTE: [Lag; kontra_voice::LAGS] = {
        let mut lags = [Lag::NONE; kontra_voice::LAGS];
        lags[1].gain = 0.0;
        lags
    };

    /// A voice a route holds at zero skips its source. Played beside one that
    /// renders in full, it must keep the same cursor, end on the same block
    /// and come back at the same level, whatever moved while it was mute.
    #[test]
    fn a_muted_voice_keeps_time_with_full_rendering() -> std::io::Result<()> {
        use kontra_voice::{FadeCurve, FadeTarget};
        type Event = fn(&mut Voice);
        // Back up over about a hundred frames, as a controller route glides.
        let unmute: Event = |v| {
            let mut lags = [Lag::NONE; kontra_voice::LAGS];
            lags[1].coef = 0.01;
            v.set_lag(lags);
        };
        let events: [(&str, usize, Event); 5] = [
            ("nothing", 0, |_| {}),
            ("release", 9, Voice::release),
            ("gain", 9, |v| v.set_gain([[0.3, 0.0], [0.0, 1.1]])),
            ("end", 9, |v| {
                v.fade_along(FadeTarget::End, 5000, FadeCurve::Square);
            }),
            ("duck", 9, |v| {
                v.fade_along(FadeTarget::Hold(0.25), 900, FadeCurve::InverseSquare);
            }),
        ];
        let envelope = Ahdsr {
            attack: 1500,
            hold: 200,
            decay: 900,
            sustain: 0.5,
            release: 4000,
            ..Ahdsr::GATE
        };
        let mut store = Store::new(StoreConfig::DEFAULT)?;
        let client = store.client();
        for step in [1.0, 0.73, 1.37] {
            for loops in [Vec::new(), crossfaded_loop()] {
                for (name, when, event) in events {
                    for back in [11, 30, usize::MAX] {
                        let mut run = |full| {
                            let region = region(&mut store, 20_000, 20_000, loops.clone())?;
                            let gain = [[0.8, 0.0], [0.0, 0.6]];
                            let mut muted = voice(region, step, gain, envelope);
                            muted.set_lag(MUTE);
                            // Coefficient 1 lands on the lag in one frame.
                            muted.render(&mut Scratch::allocate(), &client, 0, &mut [[0.0; 2]]);
                            std::io::Result::Ok(play(muted, &client, full, 60, |b, v| {
                                if b == when {
                                    event(v);
                                }
                                if b == back {
                                    unmute(v);
                                }
                            }))
                        };
                        let (skip, full) = (run(false)?, run(true)?);
                        let mut heard = false;
                        for (b, (s, f)) in skip.iter().zip(&full).enumerate() {
                            let case = format!("{name}, step {step}, back {back}, block {b}");
                            assert_eq!((s.1, s.2), (f.1, f.2), "{case}");
                            heard |= f.0.iter().any(|v| *v != 0.0);
                            for (a, b) in s.0.iter().zip(&f.0) {
                                assert!((a - b).abs() <= 1e-6, "{case}: {a} for {b}");
                            }
                        }
                        // Muted since its release or fade, it may have ended first.
                        let before = back.checked_sub(1).and_then(|b| full.get(b));
                        let returns = before.is_some_and(|b| b.1);
                        assert_eq!(heard, returns, "{name}, step {step}, back {back}");
                    }
                }
            }
        }
        Ok(())
    }

    /// The regression guard: a silent voice does not read its source. With its
    /// pages out of memory, the full render counts missing frames; the skipped
    /// one never asks.
    #[test]
    fn a_silent_voice_does_not_read_its_source() {
        struct OfflineTail(u64);

        impl kontra_stream::Source for OfflineTail {
            fn read(&self, first: u64, out: &mut [u8]) -> std::io::Result<()> {
                if first < self.0 {
                    out.fill(0);
                    Ok(())
                } else {
                    // Keep streamed pages absent deterministically so the I/O
                    // thread cannot race ahead of `full` under parallel CI load.
                    Err(std::io::Error::other("tail intentionally unstreamable"))
                }
            }
        }

        let mut store = Store::new(StoreConfig {
            request_capacity: 1,
            ..StoreConfig::DEFAULT
        })
        .unwrap();
        let client = store.client();
        let frames = 8 * PAGE_FRAMES;
        let key = BlobKey {
            file: "silent-offline-tail".into(),
            offset: 0,
            fmt: FMT,
        };
        let sample = store
            .load(
                &key,
                Arc::new(OfflineTail(PAGE_FRAMES)),
                frames,
                std::slice::from_ref(&(0..PAGE_FRAMES)),
            )
            .unwrap();
        let make_region = || Region {
            mix: None,
            table: None,
            sample: sample.clone(),
            start: 0,
            end: frames,
            loops: Region::pack_loops(Vec::new()),
            reverse: false,
        };
        let mut skipped = voice(make_region(), 1.0, ZERO, Ahdsr::GATE);
        let mut full = voice(make_region(), 1.0, ZERO, Ahdsr::GATE);
        let mut out = vec![[0.0; 2]; 3 * PAGE_FRAMES as usize];
        skipped.render(&mut Scratch::allocate(), &client, 0, &mut out);
        full.render_through_stages(&mut Scratch::allocate(), &client, 0, &mut out, |_, _| {});
        assert!(full.missing_frames() > 0);
        assert_eq!(skipped.missing_frames(), 0);
        assert_eq!(skipped.position(), full.position());
        // Nor does one a route holds at zero, released or not.
        for release in [false, true] {
            let mut muted = voice(
                make_region(),
                1.0,
                UNITY,
                Ahdsr {
                    release: 99_999,
                    ..Ahdsr::GATE
                },
            );
            muted.set_lag(MUTE);
            muted.render(&mut Scratch::allocate(), &client, 0, &mut [[0.0; 2]]);
            if release {
                muted.release();
            }
            muted.render(&mut Scratch::allocate(), &client, 1, &mut out);
            assert_eq!(muted.missing_frames(), 0);
            assert!(out.as_flattened().iter().all(|v| *v == 0.0));
        }
    }

    /// A one-pole lowpass (about 100 frames) with its state in the closure.
    fn lowpass(frames: &std::cell::Cell<usize>) -> impl FnMut(&mut [[f32; 2]]) + '_ {
        let mut z = [0.0f32; 2];
        move |io| {
            frames.set(frames.get() + io.len());
            for f in io {
                for (z, x) in z.iter_mut().zip(f.iter_mut()) {
                    *z += (*x - *z) * 0.01;
                    *x = *z;
                }
            }
        }
    }

    /// A filtered voice muted long enough to be culled, then brought back: its
    /// filter replays the frames before the cursor first, so it comes back as a
    /// voice that never stopped filtering does, without a click.
    #[test]
    fn a_culled_filtered_voice_comes_back_without_a_click() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let regions =
            [0, 1].map(|_| region(&mut store, 20_000, 20_000, crossfaded_loop()).unwrap());
        let [mut culled, mut kept] = regions.map(|r| voice(r, 0.9187, UNITY, Ahdsr::GATE));
        let (culled_frames, kept_frames) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let (mut a, mut b) = (lowpass(&culled_frames), lowpass(&kept_frames));
        let (mut sa, mut sb) = (Scratch::allocate(), Scratch::allocate());
        let mut worst = 0.0f32;
        for block in 0..100 {
            for v in [&mut culled, &mut kept] {
                match block {
                    4 => v.set_gain(ZERO),
                    70 => v.set_gain(UNITY),
                    _ => {}
                }
            }
            let now = block as u64 * 128;
            let (mut x, mut y) = (vec![[0.0f32; 2]; 128], vec![[0.0f32; 2]; 128]);
            culled.render_through(&mut sa, &client, now, &mut x, &mut a);
            kept.render_through_stages(&mut sb, &client, now, &mut y, |stage, io| {
                if stage == kontra_voice::VoiceStage::PreAmp {
                    b(io);
                }
            });
            let mut here = 0.0f32;
            for (p, q) in x.as_flattened().iter().zip(y.as_flattened()) {
                here = here.max((p - q).abs());
            }
            worst = worst.max(here);
        }
        // It was culled (its filter skipped frames, net of the replay) ...
        assert!(culled_frames.get() < kept_frames.get(), "never culled");
        // ... and came back within float noise of the voice that kept filtering.
        assert!(worst <= 1e-6, "off by {worst}");
    }

    fn dummy_hook(
        (d, _, _): &mut kontra_voice::HookState,
        ctx: kontra_voice::HookCtx<'_>,
        step: f64,
        _step_inc: f64,
        out: &mut [[f32; 2]],
    ) -> (u32, usize, bool) {
        let mut pos = d[0].max(ctx.region.start as f64);
        let end = ctx.region.end as f64;
        let active_loop = ctx
            .region
            .loops
            .as_deref()
            .and_then(|ls| ls.first())
            .filter(|l| l.end > l.start);
        let mut written = 0usize;
        for frame in out.iter_mut() {
            if let Some(lp) = active_loop
                && pos >= lp.end as f64
            {
                pos = lp.start as f64 + (pos - lp.start as f64) % (lp.end - lp.start) as f64;
            }
            if pos >= end {
                d[0] = pos;
                return (0, written, true);
            }
            *frame = [0.25, -0.25];
            pos += step * ctx.speed;
            written += 1;
        }
        d[0] = pos;
        (0, written, false)
    }

    /// Pinned frames are not read either. They are NaN here, which survives
    /// any gain, so one read shows in the output.
    #[test]
    fn a_muted_voice_does_not_read_pinned_frames() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        for step in [1.0, 0.73] {
            for loops in [Vec::new(), crossfaded_loop()] {
                let mut region = crate::common::make_region(&mut store, "nan", &[f32::NAN; 20_000]);
                region.loops = Region::pack_loops(loops);
                let mut muted = voice(region, step, [[0.8, 0.0], [0.0, 0.6]], Ahdsr::GATE);
                muted.set_lag(MUTE);
                let mut scratch = Scratch::allocate();
                muted.render(&mut scratch, &client, 0, &mut [[0.0; 2]]);
                for block in 0..8 {
                    if block == 4 {
                        muted.release();
                    }
                    let mut out = [[0.0f32; 2]; 64];
                    muted.render(&mut scratch, &client, 1 + block * 64, &mut out);
                    assert_eq!(out, [[0.0; 2]; 64], "step {step}, block {block}");
                }
            }
        }
    }

    /// A fade in after missing frames runs out under a mute, not after it.
    #[test]
    fn a_declick_does_not_wait_for_a_muted_voice() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct GatedSource {
            gate: Arc<AtomicBool>,
        }

        impl kontra_stream::Source for GatedSource {
            fn read(&self, _first: u64, out: &mut [u8]) -> std::io::Result<()> {
                while !self.gate.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
                let bytes = 0.8f32.to_le_bytes();
                for chunk in out.as_chunks_mut::<4>().0 {
                    *chunk = bytes;
                }
                Ok(())
            }
        }

        struct OpenOnDrop(Arc<AtomicBool>);
        impl OpenOnDrop {
            fn open(&self) {
                self.0.store(true, Ordering::Release);
            }
        }
        impl Drop for OpenOnDrop {
            fn drop(&mut self) {
                self.open();
            }
        }

        let gate = Arc::new(AtomicBool::new(false));
        let guard = OpenOnDrop(Arc::clone(&gate));
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let frames = 16_384u64;
        let sample = store
            .load(
                &BlobKey {
                    file: "declick".into(),
                    offset: 0,
                    fmt: crate::common::FMT,
                },
                Arc::new(GatedSource { gate }),
                frames,
                &[],
            )
            .unwrap();
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        };
        let mut muted = voice(region, 1.0, [[1.0, 0.0], [0.0, 1.0]], Ahdsr::GATE);
        let mut scratch = Scratch::allocate();
        let mut now = 0;
        let mut render = |voice: &mut Voice, frames: usize, settle: bool| {
            let mut out = vec![[0.0f32; 2]; frames];
            voice.render(&mut scratch, &client, now, &mut out);
            now += frames as u64;
            if settle {
                assert!(client.settle(std::time::Duration::from_secs(5)));
            }
            out
        };
        // Gate stays closed during the first render so the background I/O thread
        // cannot race ahead and satisfy page 0 before the audio thread misses.
        render(&mut muted, 64, false);
        assert!(muted.missing_frames() > 0);
        guard.open();
        assert!(client.settle(std::time::Duration::from_secs(5)));
        let rising = render(&mut muted, 32, true);
        assert!(rising[31][0] > 0.0 && rising[31][0] < 0.7, "{rising:?}");
        muted.set_lag(MUTE);
        render(&mut muted, 1, true);
        render(&mut muted, 512, true);
        muted.set_lag([Lag::NONE; kontra_voice::LAGS]);
        assert_eq!(render(&mut muted, 64, true), [[0.8; 2]; 64]);
    }

    /// The envelope keeps its rounding when a fade settles inside a chunk:
    /// muted or heard, it is the same to the bit.
    #[test]
    fn a_fade_settling_mid_chunk_leaves_a_muted_envelope_exact() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let envelope = Ahdsr {
            attack: 300,
            release: 3000,
            release_shape: 0.37,
            ..Ahdsr::GATE
        };
        let quiet = {
            let mut lags = MUTE;
            lags[1].gain = 0.9;
            lags
        };
        for fade in 65..190 {
            let [muted, heard] = [MUTE, quiet].map(|lags| {
                let region = region(&mut store, 20_000, 20_000, Vec::new()).unwrap();
                let mut voice = voice(region, 1.0, [[0.8, 0.0], [0.0, 0.6]], envelope);
                let mut scratch = Scratch::allocate();
                voice.set_lag(lags);
                voice.render(&mut scratch, &client, 0, &mut [[0.0; 2]; 137]);
                voice.release();
                voice.fade(kontra_voice::FadeTarget::Hold(0.7), fade);
                [200, 200].map(|n| {
                    voice.render(&mut scratch, &client, 0, &mut vec![[0.0; 2]; n]);
                    voice.envelope_level().to_bits()
                })
            });
            assert_eq!(muted, heard, "fade {fade}");
        }
    }

    /// A muted voice still asks for the pages ahead of its cursor, so it comes
    /// back in the middle of a streamed sample with nothing missing.
    #[test]
    fn a_muted_voice_keeps_streaming_for_its_return() -> std::io::Result<()> {
        let mut store = Store::new(StoreConfig::DEFAULT)?;
        let client = store.client();
        for step in [1.0, 0.73] {
            let region = crate::common::ramp_region(&mut store, 8 * PAGE_FRAMES, PAGE_FRAMES)?;
            let mut muted = voice(region, step, [[1.0, 0.0], [0.0, 1.0]], Ahdsr::GATE);
            muted.set_lag(MUTE);
            let mut scratch = Scratch::allocate();
            let blocks = (4.0 * PAGE_FRAMES as f64 / step) as u64 / 128;
            let mut out = [[0.0f32; 2]; 128];
            for block in 0..blocks {
                out.fill([0.0; 2]);
                muted.render(&mut scratch, &client, block * 128, &mut out);
                assert!(client.settle(std::time::Duration::from_secs(5)));
            }
            assert_eq!(out, [[0.0; 2]; 128]);
            muted.set_lag([Lag::NONE; kontra_voice::LAGS]);
            let from = muted.position();
            muted.render(&mut scratch, &client, blocks * 128, &mut out);
            assert_eq!(muted.missing_frames(), 0, "step {step}");
            for (i, frame) in out.iter().enumerate() {
                let want = ((from + step * i as f64) / 65_536.0) as f32;
                assert!(
                    (frame[0] - want).abs() < 1e-5,
                    "step {step}, {i}: {} for {want}",
                    frame[0]
                );
            }
        }
        Ok(())
    }

    /// Anything with a state of its own hears every frame under a zero lag:
    /// source modes, hooks, stretching and the voice's effects.
    #[test]
    fn a_zero_lag_never_skips_a_stateful_voice() -> std::io::Result<()> {
        use kontra_voice::{
            SourceModeSpec as Mode, TimeMachine1Spec, ToneMachineSpec, VintageDacSpec,
        };
        type VoiceSetup = (&'static str, fn(&mut Voice));
        let setups: [VoiceSetup; 5] = [
            ("hook", |v| {
                v.set_source_hook(Some((dummy_hook, ([0.0; 6], [0.0; 20], [0; 3]))));
            }),
            ("stretch", |v| v.set_speed(0.8)),
            ("tone machine", |v| {
                v.configure_source_mode(Some(&Mode::ToneMachine(ToneMachineSpec {
                    speed: 0.9,
                    formant: 2.0,
                    smooth: 0.5,
                    dc_filter: true,
                    out_rate: 48_000,
                })));
            }),
            ("time machine", |v| {
                v.configure_source_mode(Some(&Mode::TimeMachine1(TimeMachine1Spec {
                    speed: 0.5,
                    grain_ms: 32.0,
                    smooth: 0.5,
                    out_rate: 48_000,
                })));
            }),
            ("vintage", |v| {
                v.configure_source_mode(Some(&Mode::Vintage(VintageDacSpec {
                    model: Default::default(),
                    filter_mode: 2,
                    out_rate: 48_000,
                })));
            }),
        ];
        let mut store = Store::new(StoreConfig::DEFAULT)?;
        let client = store.client();
        for (name, setup) in setups {
            let mut run = |full| {
                let region = region(&mut store, 20_000, 20_000, crossfaded_loop())?;
                let mut muted = voice(region, 0.9, [[0.8, 0.0], [0.0, 0.6]], Ahdsr::GATE);
                setup(&mut muted);
                muted.set_lag(MUTE);
                std::io::Result::Ok(play(muted, &client, full, 40, |b, v| {
                    if b == 20 {
                        v.set_lag([Lag::NONE; kontra_voice::LAGS]);
                    }
                }))
            };
            let (skip, full) = (run(false)?, run(true)?);
            let mut heard = false;
            for (b, (s, f)) in skip.iter().zip(&full).enumerate() {
                assert_eq!((s.1, s.2), (f.1, f.2), "{name}, block {b}");
                heard |= b >= 20 && f.0.iter().any(|v| *v != 0.0);
                for (a, b) in s.0.iter().zip(&f.0) {
                    assert!((a - b).abs() <= 1e-6, "{name}: {a} for {b}");
                }
            }
            assert!(heard, "{name}");
        }

        let frames = std::cell::Cell::new(0);
        let mut filter = lowpass(&frames);
        let region = region(&mut store, 20_000, 20_000, Vec::new())?;
        let mut filtered = voice(region, 1.0, UNITY, Ahdsr::GATE);
        filtered.set_lag(MUTE);
        let mut scratch = Scratch::allocate();
        for block in 0..8 {
            let mut out = [[0.0; 2]; 128];
            filtered.render_through(&mut scratch, &client, block * 128, &mut out, &mut filter);
        }
        assert_eq!(frames.get(), 8 * 128);
        Ok(())
    }

    #[test]
    fn culled_plain_and_custom_mode_non_looping_voices_terminate_at_region_end() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let len = 4_096u64;
        let mut scratch = Scratch::allocate();
        let mut out = vec![[0.0f32; 2]; 256];

        // 1. Plain non-looping culled voice terminates right at region.end.
        let mut plain = voice(
            region(&mut store, len, len, Vec::new()).unwrap(),
            1.0,
            ZERO,
            Ahdsr::GATE,
        );
        for b in 0..32 {
            plain.render(&mut scratch, &client, b * 256, &mut out);
        }
        assert!(!plain.is_active(), "culled plain non-looping voice leaked");

        // 2. Source-hook (HQI-style) non-looping culled voice terminates at region.end.
        let mut hooked = voice(
            region(&mut store, len, len, Vec::new()).unwrap(),
            1.0,
            ZERO,
            Ahdsr::GATE,
        );
        hooked.set_source_hook(Some((dummy_hook, ([0.0; 6], [0.0; 20], [0; 3]))));
        for b in 0..32 {
            hooked.render(&mut scratch, &client, b * 256, &mut out);
        }
        assert!(
            !hooked.is_active(),
            "culled source_hook non-looping voice leaked at pos {}",
            hooked.position()
        );

        // 3. Every SourceModeEngine non-looping culled voice terminates cleanly.
        let specs: [(&str, kontra_voice::SourceModeSpec); 6] = [
            (
                "TM1",
                kontra_voice::SourceModeSpec::TimeMachine1(kontra_voice::TimeMachine1Spec {
                    speed: 1.0,
                    grain_ms: 20.0,
                    smooth: 0.5,
                    out_rate: 48_000,
                }),
            ),
            (
                "TM2",
                kontra_voice::SourceModeSpec::TimeMachine2(kontra_voice::TimeMachine2Spec {
                    speed: 1.0,
                    grain_ms: 20.0,
                    transient_copy: true,
                    out_rate: 48_000,
                }),
            ),
            (
                "TMPro",
                kontra_voice::SourceModeSpec::TimeMachinePro(kontra_voice::TimeMachineProSpec {
                    speed: 1.0,
                    keep_formants: true,
                    formant_shift: 0.0,
                    envelope_order: 0.5,
                    out_rate: 48_000,
                }),
            ),
            (
                "ToneMachine",
                kontra_voice::SourceModeSpec::ToneMachine(kontra_voice::ToneMachineSpec {
                    speed: 1.0,
                    formant: 0.0,
                    smooth: 0.5,
                    dc_filter: true,
                    out_rate: 48_000,
                }),
            ),
            (
                "Vintage",
                kontra_voice::SourceModeSpec::Vintage(kontra_voice::VintageDacSpec {
                    model: kontra_voice::VintageModel::S1200,
                    filter_mode: 0,
                    out_rate: 48_000,
                }),
            ),
            (
                "BeatMachine",
                kontra_voice::SourceModeSpec::BeatMachine(Box::new(
                    kontra_voice::BeatMachineSpec::from_slices(
                        &[kontra_voice::BeatSlice {
                            start_frame: 0,
                            end_frame: len,
                            beat_offset: 0.0,
                        }],
                        120.0,
                        48_000,
                    ),
                )),
            ),
        ];
        for (name, spec) in specs {
            let mut v = voice(
                region(&mut store, len, len, Vec::new()).unwrap(),
                1.0,
                ZERO,
                Ahdsr::GATE,
            );
            v.configure_source_mode(Some(&spec));
            for b in 0..80 {
                v.render(&mut scratch, &client, b * 256, &mut out);
            }
            assert!(
                !v.is_active(),
                "culled {name} non-looping voice leaked at pos {}",
                v.position()
            );
        }

        // 4. TimeMachinePro pitched up +1 octave (`step = 2.0`) at half speed (`speed = 0.5`)
        //    must NOT be killed prematurely at 2048 frames (step*t = 4096), and MUST terminate
        //    once stretched cursor passes region.end (8192 output frames).
        let mut stretched_tmp = voice(
            region(&mut store, len, len, Vec::new()).unwrap(),
            2.0,
            ZERO,
            Ahdsr::GATE,
        );
        stretched_tmp.configure_source_mode(Some(&kontra_voice::SourceModeSpec::TimeMachinePro(
            kontra_voice::TimeMachineProSpec {
                speed: 0.5,
                keep_formants: true,
                formant_shift: 0.0,
                envelope_order: 0.5,
                out_rate: 48_000,
            },
        )));
        for b in 0..16 {
            // 4096 output frames -> stretched read_pos = 2048 < 4096, still alive!
            stretched_tmp.render(&mut scratch, &client, b * 256, &mut out);
        }
        assert!(
            stretched_tmp.is_active(),
            "half-speed TMPro voice must stay alive while stretched cursor < region.end"
        );
        for b in 16..40 {
            // 10240 output frames -> stretched read_pos = 5120 >= 4096, finished!
            stretched_tmp.render(&mut scratch, &client, b * 256, &mut out);
        }
        assert!(
            !stretched_tmp.is_active(),
            "half-speed TMPro voice must terminate once stretched cursor passes region.end"
        );
    }

    #[test]
    fn culled_looping_held_voices_stay_alive_and_swell_back_on_cc() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let len = 4_096u64;
        let lp = vec![Loop {
            start: 512,
            end: 2_048,
            crossfade: 64,
            ..Loop::default()
        }];
        let mut scratch = Scratch::allocate();

        // Plain, source_hook, and BeatMachine held looping voices all stay alive well past
        // region.end while silent, and produce audible signal once gain swells back up.
        let mut plain = voice(
            region(&mut store, len, len, lp.clone()).unwrap(),
            1.0,
            ZERO,
            Ahdsr::GATE,
        );
        let mut hooked = voice(
            region(&mut store, len, len, lp.clone()).unwrap(),
            1.0,
            ZERO,
            Ahdsr::GATE,
        );
        hooked.set_source_hook(Some((dummy_hook, ([0.0; 6], [0.0; 20], [0; 3]))));
        let mut beat = voice(
            region(&mut store, len, len, lp).unwrap(),
            1.0,
            ZERO,
            Ahdsr::GATE,
        );
        beat.configure_beat_machine(&kontra_voice::BeatMachineSpec::from_slices(
            &[kontra_voice::BeatSlice {
                start_frame: 0,
                end_frame: len,
                beat_offset: 0.0,
            }],
            120.0,
            48_000,
        ));

        for (label, v) in [
            ("plain", &mut plain),
            ("source_hook", &mut hooked),
            ("BeatMachine", &mut beat),
        ] {
            let mut out = vec![[0.0f32; 2]; 256];
            for b in 0..64 {
                // 16,384 frames >> len (4,096) while silent and held.
                v.render(&mut scratch, &client, b * 256, &mut out);
            }
            assert!(
                v.is_active(),
                "held looping {label} voice died while silent"
            );
            // Simulate CC1/CC11 swell back up.
            v.set_gain(UNITY);
            let mut peak = 0.0f32;
            for b in 64..72 {
                out.fill([0.0; 2]);
                v.render(&mut scratch, &client, b * 256, &mut out);
                peak = peak.max(
                    out.as_flattened()
                        .iter()
                        .map(|x| x.abs())
                        .fold(0.0f32, f32::max),
                );
            }
            assert!(
                peak > 1e-3,
                "held looping {label} voice failed to swell back audibly (peak={peak})"
            );
        }
    }
}
