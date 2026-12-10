//! Thin domain adapters bridging [`kontra_protocol::edit`] snapshots onto
//! [`kontra_design`] kit composites (zero raw canvases or drawing primitives).

use std::sync::atomic::{AtomicU64, Ordering};

use kontra_design::{CONTROL, WaveMarkers, ZoneBox, mapping_grid, wave_loop};
use kontra_protocol::edit::{EditOp, EditorZone};
use morf::prelude::*;

pub use kontra_design::{code_view, cpu_bar, tree_row};

static NEXT_TX: AtomicU64 = AtomicU64::new(1);

/// Interactive Key×Velocity mapping grid backed by [`kontra_design::mapping_grid`].
#[allow(clippy::type_complexity)]
pub fn mapping_canvas(
    ui: &mut Ui,
    id: &str,
    zones: &[&EditorZone],
    selected_zone: Option<usize>,
    color: Color,
) -> (El, Option<usize>, Option<(u64, EditOp)>) {
    let boxes: Vec<ZoneBox> = zones
        .iter()
        .map(|z| ZoneBox {
            index: z.index,
            key_lo: z.key_lo,
            key_hi: z.key_hi,
            vel_lo: z.vel_lo,
            vel_hi: z.vel_hi,
        })
        .collect();
    let (grid, picked) = mapping_grid(ui, id, &boxes, selected_zone, color, CONTROL * 8.0);
    // MORF2-GAP(kit): mapping-edge-drag (zone selection via grid click; bounds edited via inspector controls)
    let _ = NEXT_TX.load(Ordering::Relaxed);
    (grid, picked, None)
}

/// Waveform and loop preview backed by [`kontra_design::wave_loop`].
#[allow(clippy::type_complexity)]
pub fn wave_loop_canvas(
    ui: &mut Ui,
    id: &str,
    zone: &EditorZone,
    _color: Color,
) -> (El, Option<(u64, EditOp)>) {
    let frames = u64::from(zone.end.max(zone.loop_end).max(1));
    let end = u64::from(zone.end).max(1).min(frames);
    let has_loop = zone.loop_end > zone.loop_start;
    let markers = WaveMarkers {
        frames,
        start: u64::from(zone.start).min(end),
        end,
        loop_start: has_loop.then_some(u64::from(zone.loop_start)),
        loop_end: has_loop.then_some(u64::from(zone.loop_end)),
    };
    let el = wave_loop(ui, id, &zone.peaks, markers, CONTROL * 6.0);
    // MORF2-GAP(kit): waveform-handle-drag (loop/start/end edited via inspector sliders)
    (el, None)
}
