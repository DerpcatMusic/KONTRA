//! Phase B Lane 1 — Non-circular real-Engine + real-Luau `L2` behavioral proofs
//! for UVI XML translation, DSP routing, live parameter wiring, oscillators,
//! modulators, and event processors.
//!
//! Every test compiles genuine UVI `.uvip` XML via `kontra_format_uvi` inside a
//! real `kontra_host::Rack` (`kontra_engine::Engine` + Luau VM), drives real MIDI
//! & UI script `:setParameter(...)` calls, renders stereo PCM, and verifies
//! observable audio/behavioral deltas against independent mathematical oracles.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::f64::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_host::rack::{
    Event, HostNote, HostPattern, Rack, RackAudio, RenderMode, Store, StoreConfig, ir,
};
use kontra_ui_model::UiModifiers;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "kontra-pb-uvi-fmt-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes a 16-bit PCM stereo WAV file at 48 kHz from `frames` of `[L, R]` in `-1..=1`.
fn write_wav_stereo(path: &Path, frames: &[[f32; 2]]) {
    let channels: u16 = 2;
    let bits: u16 = 16;
    let block_align = channels * (bits / 8);
    let byte_rate = RATE * u32::from(block_align);
    let data_bytes = (frames.len() * usize::from(block_align)) as u32;
    let riff_size = 36 + data_bytes;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &[l, r] in frames {
        let li = (l.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        let ri = (r.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        out.extend_from_slice(&li.to_le_bytes());
        out.extend_from_slice(&ri.to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

fn load_rack(dir: &Path, xml: &str) -> (Rack, RackAudio) {
    let uvip = dir.join("test.uvip");
    std::fs::write(&uvip, xml).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
    audio.set_render_mode(RenderMode::Offline);
    rack.load(0, &uvip).expect("load UVI .uvip into Rack");
    pump(&mut rack, &mut audio, 4);
    (rack, audio)
}

fn pump(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) {
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    rack.tick();
}

fn note_on_ev(key: u8) -> (u32, Event) {
    (
        0,
        Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: 1,
                clap: false,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    )
}

fn note_off_ev(key: u8) -> (u32, Event) {
    (
        0,
        Event::NoteOff(HostPattern {
            port: -1,
            channel: -1,
            key: i32::from(key),
            id: -1,
            clap: false,
        }),
    )
}

fn render_stereo_held(
    rack: &mut Rack,
    audio: &mut RackAudio,
    key: u8,
    blocks: usize,
) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    let on = [note_on_ev(key)];
    for b in 0..blocks {
        rack.tick();
        let evs: &[(u32, Event)] = if b == 0 { &on } else { &[] };
        audio.process(BLOCK, evs);
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    out
}

fn render_stereo_more(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    out
}

fn release_key(rack: &mut Rack, audio: &mut RackAudio, key: u8) {
    let off = [note_off_ev(key)];
    rack.tick();
    audio.process(BLOCK, &off);
    pump(rack, audio, 4);
}

fn set_widget(rack: &mut Rack, audio: &mut RackAudio, name: &str, value: f64) {
    let view = rack.parts()[0]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view");
    let idx = view
        .tree()
        .widgets
        .iter()
        .position(|w| w.name == name)
        .expect("missing widget");
    rack.control(0, idx, None, value, UiModifiers::default());
    pump(rack, audio, 3);
}

fn widget_text(rack: &Rack, name: &str) -> String {
    let view = rack.parts()[0]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view");
    let idx = view
        .tree()
        .widgets
        .iter()
        .position(|w| w.name == name)
        .expect("missing widget");
    view.tree().widgets[idx].text.clone()
}

fn rms_lr(buf: &[[f32; 2]]) -> (f64, f64) {
    if buf.is_empty() {
        return (0.0, 0.0);
    }
    let (sl, sr) = buf.iter().fold((0.0f64, 0.0f64), |(al, ar), &[l, r]| {
        (
            al + f64::from(l) * f64::from(l),
            ar + f64::from(r) * f64::from(r),
        )
    });
    let n = buf.len() as f64;
    ((sl / n).sqrt(), (sr / n).sqrt())
}

/// Independent Hann-windowed DFT magnitude at `freq_hz` over mono sum of `buf`.
fn dft_mag_at(buf: &[[f32; 2]], freq_hz: f64) -> f64 {
    let n = buf.len() as f64;
    let w = TAU * freq_hz / f64::from(RATE);
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    for (i, &[l, r]) in buf.iter().enumerate() {
        let win = 0.5 * (1.0 - (TAU * i as f64 / n).cos());
        let x = 0.5 * (f64::from(l) + f64::from(r)) * win;
        let ang = w * i as f64;
        re += x * ang.cos();
        im -= x * ang.sin();
    }
    (re * re + im * im).sqrt() / n
}

fn first_peak_index(buf: &[[f32; 2]], from: usize, thresh: f32) -> Option<usize> {
    buf.iter()
        .enumerate()
        .skip(from)
        .find(|&(_, &[l, r])| l.abs().max(r.abs()) >= thresh)
        .map(|(i, _)| i)
}

#[test]
fn l2_feedback_machine_delay_time_seconds_and_loop_topology() {
    let dir = TempDir::new("fb");
    let mut impulse = vec![[0.0f32; 2]; 4096];
    impulse[0] = [0.9, 0.9];
    write_wav_stereo(&dir.path().join("imp.wav"), &impulse);

    // 1. DelayTime="0.004" (4 ms = 192 samples) vs DelayTime="0.04" (40 ms = 1920 samples).
    let make_xml = |delay_s: &str| {
        format!(
            r#"<UVI4><Program Gain="1">
              <Layers><Layer Gain="1" Pan="0">
                <Inserts>
                  <FeedbackMachine Bypass="0" DelayTime="{delay_s}" Feedback="0.6" Mix="0.5"/>
                </Inserts>
                <Keygroups><Keygroup LowKey="0" HighKey="127">
                  <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
                </Keygroup></Keygroups>
              </Layer></Layers>
            </Program></UVI4>"#
        )
    };

    let (mut r4, mut a4) = load_rack(dir.path(), &make_xml("0.004"));
    let out_4ms = render_stereo_held(&mut r4, &mut a4, 60, 16);

    let (mut r40, mut a40) = load_rack(dir.path(), &make_xml("0.04"));
    let out_40ms = render_stereo_held(&mut r40, &mut a40, 60, 16);

    let echo_4ms = first_peak_index(&out_4ms, 40, 0.1).expect("4ms echo");
    let echo_40ms = first_peak_index(&out_40ms, 40, 0.1).expect("40ms echo");
    assert!(
        (echo_4ms as i32 - 192).abs() <= 10,
        "DelayTime=0.004 must echo near 192 samples (4ms), got {echo_4ms}"
    );
    assert!(
        (echo_40ms as i32 - 1920).abs() <= 10,
        "DelayTime=0.04 must echo near 1920 samples (40ms), got {echo_40ms}"
    );

    // 2. Feedback loop topology: LPF inside <Chains> must re-filter every feedback pass!
    let loop_xml = r#"<UVI4><Program Gain="1">
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <FeedbackMachine Bypass="0" DelayTime="0.015" Feedback="0.7" Mix="1.0"><Chains>
            <AuxEffect Name="Chain1" Bypass="0" Gain="1" Pan="0"><Inserts>
              <XpanderFilter Bypass="0" Freq="1200" Q="0" Mode="3" DistortionType="0" Drive="0" Fat="0" Algorithm="0"/>
            </Inserts></AuxEffect>
          </Chains></FeedbackMachine>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;
    let (mut rl, mut al) = load_rack(dir.path(), loop_xml);
    let out_loop = render_stereo_held(&mut rl, &mut al, 60, 12);
    let hf_ratio = |slice: &[[f32; 2]]| {
        let hi = dft_mag_at(slice, 4000.0) + dft_mag_at(slice, 6000.0);
        let lo = dft_mag_at(slice, 200.0) + dft_mag_at(slice, 400.0);
        hi / lo.max(1e-9)
    };
    let r0 = hf_ratio(&out_loop[0..400]);
    let r1 = hf_ratio(&out_loop[720..1120]);
    assert!(
        r1 < r0 * 0.7,
        "feedback echo must re-enter chain LPF (r1={r1:.4} should be < 0.7 * r0={r0:.4})"
    );
}

#[test]
fn l2_track_delay_onset_sample_delay_and_live_lua_knob() {
    let dir = TempDir::new("td");
    let mut impulse = vec![[0.0f32; 2]; 4096];
    impulse[0] = [0.9, 0.9];
    write_wav_stereo(&dir.path().join("imp.wav"), &impulse);

    let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local td = Program.layers[1].inserts[1]
        local k = Knob("DelayMs", 15, 0, 50)
        k.changed = function(self)
          td:setParameter("DelayTime", self.value / 1000)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <TrackDelay Bypass="0" DelayTime="0.015" SyncToHost="0"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

    let (mut rack, mut audio) = load_rack(dir.path(), xml);

    // Initial DelayTime = 0.015 s = 720 samples @ 48 kHz.
    let out1 = render_stereo_held(&mut rack, &mut audio, 60, 8);
    let onset1 = first_peak_index(&out1, 0, 0.2).expect("delayed impulse at 15ms");
    assert!(
        (onset1 as i32 - 720).abs() <= 8,
        "TrackDelay 0.015s must delay onset to ~720 samples, got {onset1}"
    );
    release_key(&mut rack, &mut audio, 60);

    // Live Lua `:setParameter("DelayTime", 5 / 1000)` -> 240 samples (allow delay smoother to settle).
    set_widget(&mut rack, &mut audio, "DelayMs", 5.0);
    pump(&mut rack, &mut audio, 32);
    let out2 = render_stereo_held(&mut rack, &mut audio, 60, 8);
    let onset2 = first_peak_index(&out2, 0, 0.2).expect("delayed impulse at 5ms");
    assert!(
        (onset2 as i32 - 240).abs() <= 8,
        "live Lua TrackDelay 0.005s must shift onset to ~240 samples, got {onset2}"
    );
}

#[test]
fn l2_gain_matrix_live_lua_stereo_channel_routing() {
    let dir = TempDir::new("gm");
    let frames: Vec<[f32; 2]> = (0..24_000)
        .map(|i| {
            let s = (TAU * 440.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.6;
            [s, 0.0] // Left-only source
        })
        .collect();
    write_wav_stereo(&dir.path().join("left_only.wav"), &frames);

    let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local gm = Program.layers[1].inserts[1]
        local sw = OnOffButton("SwapLR", false)
        sw.changed = function(self)
          if self.value then
            gm:setParameter("Gain_1_1", 0)
            gm:setParameter("Gain_1_2", 1)
          else
            gm:setParameter("Gain_1_1", 1)
            gm:setParameter("Gain_1_2", 0)
          end
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <GainMatrix Bypass="0" Gain_1_1="1" Gain_1_2="0" Gain_2_1="0" Gain_2_2="0"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./left_only.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

    let (mut rack, mut audio) = load_rack(dir.path(), xml);

    // Initial: Gain_1_1=1, Gain_1_2=0 -> L loud, R silent.
    let a = render_stereo_held(&mut rack, &mut audio, 60, 8);
    let (l1, r1) = rms_lr(&a[512..]);
    assert!(
        l1 > 0.1 && r1 < 1e-4,
        "expected L>0.1 R~0 initially, got L={l1} R={r1}"
    );

    // Flip via real Lua script -> Gain_1_1=0, Gain_1_2=1 -> L silent, R loud!
    set_widget(&mut rack, &mut audio, "SwapLR", 1.0);
    let b = render_stereo_more(&mut rack, &mut audio, 8);
    let (l2, r2) = rms_lr(&b[512..]);
    assert!(
        l2 < 1e-4 && r2 > 0.1,
        "after live Lua GainMatrix swap expected L~0 R>0.1, got L={l2} R={r2}"
    );
}

#[test]
fn l2_bus_router_send_gain_live_lua_audio_delta() {
    let dir = TempDir::new("br");
    let frames: Vec<[f32; 2]> = (0..24_000)
        .map(|i| {
            let s = (TAU * 440.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.5;
            [s, s]
        })
        .collect();
    write_wav_stereo(&dir.path().join("tone.wav"), &frames);

    // Exact Augmented Orchestra pattern: Program.layers[1].sends[1]:setParameter("Gain", v).
    let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local send = Program.layers[1].sends[1]
        local k = Knob("SendGain", 0, 0, 1)
        k.changed = function(self)
          send:setParameter("Gain", self.value)
        end
        local ty = Label("SendType")
        ty.text = send:getType()
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1" Gain="0" Pan="0">
        <BusRouters>
          <BusRouter Name="Send1" Bypass="0" Gain="0" Destination="../../Aux0" PreFader="1"/>
        </BusRouters>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./tone.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1"/>
      </Auxs>
    </Program></UVI4>"#;

    let (mut rack, mut audio) = load_rack(dir.path(), xml);
    assert_eq!(widget_text(&rack, "SendType"), "BusRouter");

    // At initial Gain="0", output is silent.
    let quiet = render_stereo_held(&mut rack, &mut audio, 60, 8);
    let (ql, qr) = rms_lr(&quiet[256..]);
    assert!(
        ql < 1e-4 && qr < 1e-4,
        "BusRouter Gain=0 must be silent, got ({ql}, {qr})"
    );

    // Turn send up to 1.0 via Lua `Program.layers[1].sends[1]:setParameter("Gain", 1.0)`!
    set_widget(&mut rack, &mut audio, "SendGain", 1.0);
    let loud = render_stereo_more(&mut rack, &mut audio, 8);
    let (ll, lr) = rms_lr(&loud[256..]);
    assert!(
        ll > 0.15 && lr > 0.15,
        "live BusRouter Gain=1.0 must audibly feed Aux0, got ({ll}, {lr})"
    );
}

#[test]
fn l2_keygroup_one_pole_and_xpander_filters_live_lua_freq_mode_and_keytracking() {
    let dir = TempDir::new("kgf");
    let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local kg = Program.layers[1].keygroups[1]
        local op = kg.inserts[1]
        local xf = kg.inserts[2]
        local bus_xf = Program.layers[1].inserts[1]
        local k_op = Knob("OpFreq", 16000, 50, 20000)
        k_op.changed = function(self) op:setParameter("Freq", self.value) end
        local k_xf_f = Knob("XfFreq", 16000, 50, 20000)
        k_xf_f.changed = function(self) xf:setParameter("Freq", self.value) end
        local k_bxf_f = Knob("BusXfFreq", 16000, 50, 20000)
        k_bxf_f.changed = function(self) bus_xf:setParameter("Freq", self.value) end
        local k_bxf_m = Knob("BusXfMode", 3, 0, 11)
        k_bxf_m.changed = function(self) bus_xf:setParameter("Mode", self.value) end
        local ty = Label("Types")
        ty.text = op:getType() .. ":" .. xf:getType()
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <XpanderFilter Name="BusXF" Bypass="0" Freq="16000" Q="0.2" Drive="0" Mode="3" Algorithm="0" Fat="0"/>
        </Inserts>
        <Keygroups>
          <Keygroup LowKey="0" HighKey="127">
            <Inserts>
              <OnePole Name="OP" Bypass="0" Freq="16000" Mode="0" KeyTracking="1"/>
              <XpanderFilter Name="XF" Bypass="0" Freq="16000" Q="0.2" Drive="0" Mode="3" Algorithm="0" Fat="0" KeyTracking="1"/>
            </Inserts>
            <Oscillators><MinBlepGenerator Bypass="0" BaseNote="60" Waveform="1"/></Oscillators>
          </Keygroup>
        </Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

    let (mut rack, mut audio) = load_rack(dir.path(), xml);
    assert_eq!(widget_text(&rack, "Types"), "OnePole:XpanderFilter");

    // 1. Open filters (16 kHz) on bright C3 sawtooth (~131 Hz).
    let bright = render_stereo_held(&mut rack, &mut audio, 48, 16);
    let hi_open = dft_mag_at(&bright[1024..], 2620.0) + dft_mag_at(&bright[1024..], 3930.0);

    // 2. Live Lua `op:setParameter("Freq", 200)` on keygroup OnePole (KeyTracking="1") -> highs drop >10 dB.
    set_widget(&mut rack, &mut audio, "OpFreq", 200.0);
    let dark_op = render_stereo_more(&mut rack, &mut audio, 16);
    let hi_closed_op = dft_mag_at(&dark_op[1024..], 2620.0) + dft_mag_at(&dark_op[1024..], 3930.0);
    let op_drop_db = 20.0 * (hi_open / hi_closed_op.max(1e-9)).log10();
    assert!(
        op_drop_db > 10.0,
        "live Lua OnePole Freq 16kHz -> 200Hz must cut highs by >10 dB, got {op_drop_db:.2} dB"
    );

    // 3. Re-open OnePole, live-close keygroup XpanderFilter (KeyTracking="1") Freq -> 300 Hz -> highs drop >15 dB!
    set_widget(&mut rack, &mut audio, "OpFreq", 16_000.0);
    set_widget(&mut rack, &mut audio, "XfFreq", 300.0);
    let dark_xf = render_stereo_more(&mut rack, &mut audio, 16);
    let hi_closed_xf = dft_mag_at(&dark_xf[1024..], 2620.0) + dft_mag_at(&dark_xf[1024..], 3930.0);
    let xf_drop_db = 20.0 * (hi_open / hi_closed_xf.max(1e-9)).log10();
    assert!(
        xf_drop_db > 15.0,
        "live Lua keygroup XpanderFilter Freq 16kHz -> 300Hz must cut highs by >15 dB, got {xf_drop_db:.2} dB"
    );

    // 4. Re-open keygroup XpanderFilter, switch Layer XpanderFilter to HP2 (Mode=5) @ 1500 Hz -> cuts 131 Hz fundamental >12 dB!
    set_widget(&mut rack, &mut audio, "XfFreq", 16_000.0);
    let lo_lp = dft_mag_at(
        &render_stereo_more(&mut rack, &mut audio, 16)[1024..],
        130.81,
    );
    set_widget(&mut rack, &mut audio, "BusXfFreq", 1500.0);
    set_widget(&mut rack, &mut audio, "BusXfMode", 5.0);
    let lo_hp = dft_mag_at(
        &render_stereo_more(&mut rack, &mut audio, 16)[1024..],
        130.81,
    );
    let hp_cut_db = 20.0 * (lo_lp / lo_hp.max(1e-9)).log10();
    assert!(
        hp_cut_db > 12.0,
        "live Lua XpanderFilter LP->HP @ 1500Hz must cut 131Hz fundamental by >12 dB, got {hp_cut_db:.2} dB"
    );
}

#[test]
fn l2_digital_eq_disabled_band_live_lua_enabled_toggle() {
    let dir = TempDir::new("deq");
    let frames: Vec<[f32; 2]> = (0..24_000)
        .map(|i| {
            let s = (TAU * 1000.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.1;
            [s, s]
        })
        .collect();
    write_wav_stereo(&dir.path().join("sine1k.wav"), &frames);

    // Exact VWinds pattern: Lua script concatenates `"Enabled"..i`.
    let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local eq = Program.layers[1].inserts[1]
        local b = OnOffButton("Band1", false)
        b.changed = function(self)
          local i = 1
          eq:setParameter("Enabled"..i, self.value)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <DigitalEq Bypass="0" GainScale="1"
            Enabled1="0" Type1="6" Slope1="0" Freq1="1000" Gain1="12" Bandwidth1="0.5"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine1k.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

    let (mut rack, mut audio) = load_rack(dir.path(), xml);

    // Band 1 disabled initially -> flat 0 dB.
    let off_buf = render_stereo_held(&mut rack, &mut audio, 60, 16);
    let (rms_off, _) = rms_lr(&off_buf[1024..]);

    // Enable band 1 live (+12 dB peak @ 1000 Hz) via real Lua `setParameter("Enabled"..1, true)`!
    set_widget(&mut rack, &mut audio, "Band1", 1.0);
    let on_buf = render_stereo_more(&mut rack, &mut audio, 16);
    let (rms_on, _) = rms_lr(&on_buf[1024..]);
    let boost_db = 20.0 * (rms_on / rms_off.max(1e-9)).log10();
    assert!(
        (10.5..=13.5).contains(&boost_db),
        "toggling DigitalEq Enabled1 0->1 (+12 dB @ 1kHz) must boost by ~12 dB, got {boost_db:.2} dB"
    );
}

#[test]
fn l2_sampled_reverb_damping_and_live_normalize_power() {
    let dir = TempDir::new("sr");
    let mut imp = vec![[0.0f32; 2]; 4096];
    imp[0] = [0.8, 0.8];
    write_wav_stereo(&dir.path().join("imp.wav"), &imp);

    // Broadband decaying stereo IR with low (200 Hz) and high (8 kHz) content.
    let ir_frames: Vec<[f32; 2]> = (0..9600)
        .map(|i| {
            let env = (-4.0 * i as f64 / 9600.0).exp();
            let lo = (TAU * 200.0 * i as f64 / f64::from(RATE)).sin();
            let hi = (TAU * 8000.0 * i as f64 / f64::from(RATE)).sin();
            let v = (0.35 * (lo + hi) * env) as f32;
            [v, v]
        })
        .collect();
    write_wav_stereo(&dir.path().join("ir.wav"), &ir_frames);

    let xml_open = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local sr = Program.layers[1].inserts[1]
        local b = OnOffButton("Norm", false)
        b.changed = function(self)
          sr:setParameter("NormalizePower", self.value)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <SampledReverb Bypass="0" SamplePath="./ir.wav" Wet="1" Dry="0" NormalizePower="0" DampingLow="0" DampingHigh="0" Width="0"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;
    let xml_damped = xml_open.replace(r#"DampingHigh="0""#, r#"DampingHigh="0.95""#);

    let (mut ro, mut ao) = load_rack(dir.path(), xml_open);
    let (mut rd, mut ad) = load_rack(dir.path(), &xml_damped);

    let out_open = render_stereo_held(&mut ro, &mut ao, 60, 32);
    let out_damped = render_stereo_held(&mut rd, &mut ad, 60, 32);

    let hi_open = dft_mag_at(&out_open[2048..], 8000.0);
    let hi_damped = dft_mag_at(&out_damped[2048..], 8000.0);
    let damp_db = 20.0 * (hi_open / hi_damped.max(1e-9)).log10();
    assert!(
        damp_db > 6.0,
        "SampledReverb DampingHigh=0.95 must attenuate 8kHz tail by >6 dB, got {damp_db:.2} dB"
    );

    // Live Lua NormalizePower toggle (0 -> 1) boosts wet gain by ~20 dB (1 / RAW_WET = 10x).
    let (rms_raw, _) = rms_lr(&out_open[512..4096]);
    release_key(&mut ro, &mut ao, 60);
    set_widget(&mut ro, &mut ao, "Norm", 1.0);
    pump(&mut ro, &mut ao, 48);
    let out_norm = render_stereo_held(&mut ro, &mut ao, 60, 32);
    let (rms_norm, _) = rms_lr(&out_norm[512..4096]);
    let norm_db = 20.0 * (rms_norm / rms_raw.max(1e-9)).log10();
    assert!(
        (18.0..=22.0).contains(&norm_db),
        "live Lua NormalizePower 0->1 must boost wet gain by ~20 dB, got {norm_db:.2} dB"
    );
}

#[test]
fn l2_attack_decay_env_has_zero_hold_no_one_second_bug() {
    let dir = TempDir::new("ad");
    let xml = r#"<UVI4><Program Gain="1">
      <ControlSignalSources>
        <AttackDecayEnv Name="AD1" Bypass="0" Attack="0.005" DecayTime="0.04"/>
      </ControlSignalSources>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="$Program/AD1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><MinBlepGenerator Bypass="0" BaseNote="60" Waveform="0"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#;

    let (mut rack, mut audio) = load_rack(dir.path(), xml);
    // Hold note for 250 ms (48 blocks * 256 = 12,288 samples) without releasing.
    let out = render_stereo_held(&mut rack, &mut audio, 60, 48);
    let (peak_rms, _) = rms_lr(&out[240..960]); // 5..20 ms
    let (tail_rms, _) = rms_lr(&out[7200..11_520]); // 150..240 ms (must be fully decayed!)
    assert!(
        peak_rms > 0.1,
        "expected audible attack peak, got {peak_rms}"
    );
    let decay_db = 20.0 * (peak_rms / tail_rms.max(1e-9)).log10();
    assert!(
        decay_db > 25.0,
        "AttackDecayEnv (5ms/40ms, hold=0) must decay >25 dB by 150ms, got {decay_db:.2} dB"
    );
}

#[test]
fn l2_drunk_and_std_random_honor_rate_attribute() {
    let dir = TempDir::new("rand");
    let run_mod = |tag: &str, rate: &str| {
        let xml = format!(
            r#"<UVI4><Program Gain="1">
              <ControlSignalSources>
                <{tag} Name="R1" Bypass="0" Rate="{rate}" Depth="1.0" Step="0.8"/>
              </ControlSignalSources>
              <Layers><Layer Gain="1" Pan="0"><Keygroups>
                <Keygroup LowKey="0" HighKey="127">
                  <Connections>
                    <SignalConnection Ratio="1.0" Source="$Program/R1" Destination="Pan" ConnectionMode="0" Bypass="0" Inverted="0"/>
                  </Connections>
                  <Oscillators><MinBlepGenerator Bypass="0" BaseNote="60" Waveform="0"/></Oscillators>
                </Keygroup>
              </Keygroups></Layer></Layers>
            </Program></UVI4>"#
        );
        let (mut rack, mut audio) = load_rack(dir.path(), &xml);
        let buf = render_stereo_held(&mut rack, &mut audio, 60, 94); // ~0.5 s
        let pan_series: Vec<f64> = buf
            .chunks(128)
            .skip(2)
            .map(|c| {
                let (l, r) = rms_lr(c);
                (r - l) / (r + l + 1e-9)
            })
            .collect();
        pan_series
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .sum::<f64>()
    };

    let drunk_slow = run_mod("Drunk", "1.0");
    let drunk_fast = run_mod("Drunk", "16.0");
    assert!(
        drunk_fast > drunk_slow * 2.0 && drunk_fast > 0.05,
        "Drunk Rate=16Hz must vary >2x faster than Rate=1Hz (slow={drunk_slow:.4}, fast={drunk_fast:.4})"
    );

    let std_slow = run_mod("StdRandom", "1.0");
    let std_fast = run_mod("StdRandom", "24.0");
    assert!(
        std_fast > std_slow * 2.0 && std_fast > 0.5,
        "StdRandom Rate=24Hz must vary >2x faster than Rate=1Hz (slow={std_slow:.4}, fast={std_fast:.4})"
    );
}

#[test]
fn l2_fm_oscillator_produces_real_spectral_sidebands_not_pure_sine() {
    let dir = TempDir::new("fm");
    let render_fm = |level_b: &str, fb: &str| {
        let xml = format!(
            r#"<UVI4><Program Gain="1">
              <Layers><Layer Gain="1" Pan="0"><Keygroups>
                <Keygroup LowKey="0" HighKey="127">
                  <Oscillators>
                    <FmOscillator Bypass="0" BaseNote="69" RatioA="1" RatioB="2" LevelB="{level_b}" Feedback="{fb}"/>
                  </Oscillators>
                </Keygroup>
              </Keygroups></Layer></Layers>
            </Program></UVI4>"#
        );
        let (mut rack, mut audio) = load_rack(dir.path(), &xml);
        let buf = render_stereo_held(&mut rack, &mut audio, 69, 32); // A4 = 440 Hz
        let seg = &buf[2048..6144];
        let fund = dft_mag_at(seg, 440.0);
        let sidebands = dft_mag_at(seg, 1320.0) + dft_mag_at(seg, 2200.0) + dft_mag_at(seg, 3080.0);
        (fund, sidebands)
    };

    let (fund_clean, sb_clean) = render_fm("0.0", "0.0");
    let (fund_fm, sb_fm) = render_fm("0.8", "0.3");
    let clean_ratio_db = 20.0 * (sb_clean / fund_clean.max(1e-9)).log10();
    let fm_ratio_db = 20.0 * (sb_fm / fund_fm.max(1e-9)).log10();
    assert!(
        clean_ratio_db < -35.0,
        "unmodulated FmOscillator should be clean sine, got sideband ratio {clean_ratio_db:.2} dB"
    );
    assert!(
        fm_ratio_db > -12.0,
        "modulated FmOscillator must emit strong FM/PM sidebands (>-12 dB), got {fm_ratio_db:.2} dB"
    );
}

#[test]
fn l2_organ_drawbar_gain_0_to_8_harmonic_spectrum_single_group() {
    let dir = TempDir::new("organ");
    // DrawbarGain0 (16' = 220Hz) = 1.0, DrawbarGain2 (8' = 440Hz) = 0.0 (OFF!),
    // DrawbarGain3 (4' = 880Hz) = 1.0, DrawbarGain4 (2⅔' = 1320Hz) = 1.0.
    let xml = r#"<UVI4><Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators>
            <Organ Bypass="0" BaseNote="69"
              DrawbarGain0="1.0" DrawbarGain1="0.0" DrawbarGain2="0.0"
              DrawbarGain3="1.0" DrawbarGain4="1.0"/>
          </Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#;

    let uvip = dir.path().join("organ.uvip");
    std::fs::write(&uvip, xml).unwrap();
    let inst = kontra_format_uvi::load(&uvip).expect("load organ uvip");
    assert_eq!(
        inst.groups.len(),
        1,
        "Organ must lower into ONE single ir::Group, not clone 9 groups"
    );
    assert_eq!(inst.groups[0].zones.len(), 3);

    let (mut rack, mut audio) = load_rack(dir.path(), xml);
    let buf = render_stereo_held(&mut rack, &mut audio, 69, 32); // A4 = 440 Hz
    let seg = &buf[2048..6144];
    let p_220 = dft_mag_at(seg, 220.0);
    let p_440 = dft_mag_at(seg, 440.0);
    let p_880 = dft_mag_at(seg, 880.0);
    let p_1320 = dft_mag_at(seg, 1320.0);

    // Exact theoretical Hann-windowed DFT magnitude for 3 equal drawbars: 1/3 * 0.5 * 0.5 * 0.5 = 0.04167.
    assert!(p_220 > 0.03, "16' drawbar (220 Hz) missing: {p_220}");
    assert!(p_880 > 0.03, "4' drawbar (880 Hz) missing: {p_880}");
    assert!(p_1320 > 0.03, "2⅔' drawbar (1320 Hz) missing: {p_1320}");
    assert!(
        (p_220 / p_880 - 1.0).abs() < 0.15 && (p_1320 / p_880 - 1.0).abs() < 0.15,
        "equal-gain drawbars must have matched DFT amplitudes: 220={p_220:.4}, 880={p_880:.4}, 1320={p_1320:.4}"
    );
    let notch_db = 20.0 * (p_880 / p_440.max(1e-9)).log10();
    assert!(
        notch_db > 35.0,
        "8' drawbar (DrawbarGain2=0.0, 440 Hz) must be silent (>35 dB below active drawbars), got {notch_db:.2} dB"
    );
}

#[test]
fn l2_event_processors_order_layer_scope_and_element_get_type() {
    let dir = TempDir::new("ep");
    let xml = r#"<UVI4><Program Name="MultiLayerEP" Gain="1">
      <EventProcessors>
        <Arpeggiator Name="ProgArp" Bypass="0" Mode="0" Resolution="0.25" StepLength="0.5" Octave="1" Hold="1"/>
        <ScriptProcessor Name="ProgScript" Bypass="0"><script><![CDATA[
          local info = Label("Types")
          info.text = Program:getType() .. "," .. Program.layers[1]:getType() .. "," .. Program.layers[1].keygroups[1]:getType() .. "," .. Program.layers[1].keygroups[1].oscillators[1]:getType()
        ]]></script></ScriptProcessor>
      </EventProcessors>
      <Layers>
        <Layer Name="L1" Gain="1" Pan="0">
          <Keygroups><Keygroup LowKey="0" HighKey="59">
            <Oscillators><MinBlepGenerator Bypass="0" Waveform="0"/></Oscillators>
          </Keygroup></Keygroups>
        </Layer>
        <Layer Name="L2" Gain="1" Pan="0">
          <EventProcessors>
            <ScriptProcessor Name="L2Script" Bypass="0"><script><![CDATA[
              function onNote(e) end
            ]]></script></ScriptProcessor>
            <MidiOut Name="L2Out" Bypass="0" MidiChannel="5"/>
          </EventProcessors>
          <Keygroups><Keygroup LowKey="60" HighKey="127">
            <Oscillators><MinBlepGenerator Bypass="0" Waveform="1"/></Oscillators>
          </Keygroup></Keygroups>
        </Layer>
      </Layers>
    </Program></UVI4>"#;

    let uvip = dir.path().join("ep.uvip");
    std::fs::write(&uvip, xml).unwrap();
    let inst = kontra_format_uvi::load(&uvip).expect("load ep uvip");
    assert!(ir::validate(&inst).is_empty(), "{:?}", ir::validate(&inst));

    // Exact XML order: ProgArp (0) -> ProgScript (1) -> L2Script (2) -> L2Out (3).
    let names: Vec<&str> = inst.scripts.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["ProgArp", "ProgScript", "L2Script", "L2Out"]);

    // Layer 2 script carries __scope.lua `{ layer = 2 }` and binds `this.parent = Program.layers[2]`.
    let l2_scope = inst.scripts[2]
        .data
        .iter()
        .find(|(k, _)| k == "__scope.lua")
        .map(|(_, v)| std::str::from_utf8(v).unwrap())
        .unwrap();
    assert!(l2_scope.contains("layer = 2"), "got {l2_scope}");
    assert!(inst.scripts[2].source.contains("Program.layers[2]"));

    // MidiOut emits both Event.NoteOn and Event.NoteOff on channel 5 (no hanging notes!).
    assert!(inst.scripts[3].source.contains("Event.NoteOn"));
    assert!(inst.scripts[3].source.contains("Event.NoteOff"));
    assert!(inst.scripts[3].source.contains("channel = 5"));

    // Real Luau VM executes Element:getType() against __program.lua `kind` metadata!
    let type_xml = r#"<UVI4><Program Name="TypesCheck" Gain="1">
      <EventProcessors>
        <ScriptProcessor Name="TypeScript" Bypass="0"><script><![CDATA[
          local info = Label("Types")
          info.text = Program:getType() .. "," .. Program.layers[1]:getType() .. "," .. Program.layers[1].keygroups[1]:getType() .. "," .. Program.layers[1].keygroups[1].oscillators[1]:getType()
        ]]></script></ScriptProcessor>
      </EventProcessors>
      <Layers>
        <Layer Name="L1" Gain="1" Pan="0">
          <Keygroups><Keygroup LowKey="0" HighKey="127">
            <Oscillators><MinBlepGenerator Bypass="0" Waveform="0"/></Oscillators>
          </Keygroup></Keygroups>
        </Layer>
      </Layers>
    </Program></UVI4>"#;
    let (rack, _audio) = load_rack(dir.path(), type_xml);
    assert_eq!(
        widget_text(&rack, "Types"),
        "Program,Layer,Keygroup,MinBlepGenerator"
    );
}
