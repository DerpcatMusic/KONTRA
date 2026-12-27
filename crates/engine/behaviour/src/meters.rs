//! Live gain-reduction and RMS/peak level tracking for effect slots.
//! All structures are fixed-size and allocation-free on the audio thread.

use kontra_ir as ir;

/// Maximum tracked gain-reduction meter slots (zero-allocation fixed table).
pub const MAX_METER_SLOTS: usize = 32;

#[derive(Clone, Copy, Default)]
struct MeterEntry {
    key: u64,
    active: bool,
    gr_db: f32,
    level_lin: f32,
}

/// Fixed-capacity FX gain-reduction and level meter table updated at span rate.
pub struct FxMeters {
    entries: [MeterEntry; MAX_METER_SLOTS],
    next_evict: usize,
}

impl Default for FxMeters {
    fn default() -> Self {
        Self::new()
    }
}

impl FxMeters {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: [MeterEntry {
                key: 0,
                active: false,
                gr_db: 0.0,
                level_lin: 0.0,
            }; MAX_METER_SLOTS],
            next_evict: 0,
        }
    }

    #[inline]
    pub const fn address_key(group: i32, slot: i32, generic: i32) -> u64 {
        let g = (group as i64 + 16) as u64 & 0xFFFF;
        let s = (slot as i64 + 16) as u64 & 0xFFFF;
        let gen_id = (generic as i64 + 16) as u64 & 0xFFFF;
        (g << 32) | (s << 16) | gen_id
    }

    /// Returns `true` when every active meter entry has decayed to exact silence.
    #[must_use]
    #[inline]
    pub fn is_settled(&self) -> bool {
        self.entries
            .iter()
            .all(|e| !e.active || (e.gr_db == 0.0 && e.level_lin == 0.0))
    }

    /// Updates all slots inside `effects` using `span`.
    pub fn update_slice(
        &mut self,
        group: i32,
        generic: i32,
        effects: &[Option<ir::Effect>],
        span: &[[f32; 2]],
        rate: u32,
    ) {
        let mut cached_peak: Option<f32> = None;
        for (slot_idx, slot) in effects.iter().enumerate() {
            if let Some(effect) = slot {
                let Some(params) = dynamics_params(effect) else {
                    continue;
                };
                if effect.bypass || span.is_empty() || rate == 0 {
                    self.write(group, slot_idx as i32, generic, 0.0, 0.0);
                    continue;
                }
                let peak = *cached_peak.get_or_insert_with(|| {
                    let mut p = 0.0f32;
                    for &[l, r] in span {
                        p = p.max(l.abs().max(r.abs()));
                    }
                    p
                });
                self.update_with_peak(
                    Self::address_key(group, slot_idx as i32, generic),
                    params,
                    peak,
                    span.len(),
                    rate,
                );
            }
        }
    }

    /// Updates gain-reduction and linear level for the addressed effect slot.
    pub fn update(
        &mut self,
        group: i32,
        slot: i32,
        generic: i32,
        effect: &ir::Effect,
        span: &[[f32; 2]],
        rate: u32,
    ) {
        let Some(params) = dynamics_params(effect) else {
            return;
        };
        if effect.bypass || span.is_empty() || rate == 0 {
            self.write(group, slot, generic, 0.0, 0.0);
            return;
        }
        let mut peak = 0.0f32;
        for &[l, r] in span {
            peak = peak.max(l.abs().max(r.abs()));
        }
        self.update_with_peak(
            Self::address_key(group, slot, generic),
            params,
            peak,
            span.len(),
            rate,
        );
    }

    fn update_with_peak(
        &mut self,
        key: u64,
        (thresh_db, ratio, attack_ms, release_ms, makeup_db): (f32, f32, f32, f32, f32),
        peak: f32,
        span_len: usize,
        rate: u32,
    ) {
        let level_db = if peak > 1e-7 {
            20.0 * peak.log10()
        } else {
            -140.0
        };
        let over = (level_db - thresh_db).max(0.0);
        let target_gr_db = if ratio > 1.001 {
            -(over * (1.0 - 1.0 / ratio))
        } else {
            0.0
        };
        if peak == 0.0 && target_gr_db == 0.0 {
            // Fast path: if meter entry does not exist or is already settled at 0, skip exp().
            if let Some(entry) = self.entries.iter_mut().find(|e| e.active && e.key == key) {
                if entry.gr_db == 0.0 && entry.level_lin == 0.0 {
                    return;
                }
            } else {
                return;
            }
        }
        let dt_ms = span_len as f32 * 1000.0 / rate as f32;
        if let Some(entry) = self.find_or_alloc(key) {
            let prev_gr = entry.gr_db;
            let tau_ms = if target_gr_db < prev_gr {
                attack_ms.max(0.5)
            } else {
                release_ms.max(5.0)
            };
            let alpha = 1.0 - (-dt_ms / tau_ms).exp();
            let mut next_gr = (prev_gr + (target_gr_db - prev_gr) * alpha).min(0.0);
            if target_gr_db == 0.0 && next_gr > -1e-4 {
                next_gr = 0.0;
            }
            let _ = makeup_db;
            entry.gr_db = next_gr;
            entry.level_lin = peak;
        }
    }

    fn find_or_alloc(&mut self, key: u64) -> Option<&mut MeterEntry> {
        if let Some(i) = self.entries.iter().position(|e| e.active && e.key == key) {
            return self.entries.get_mut(i);
        }
        let fresh = MeterEntry {
            key,
            active: true,
            gr_db: 0.0,
            level_lin: 0.0,
        };
        if let Some(i) = self.entries.iter().position(|e| !e.active) {
            let slot = self.entries.get_mut(i)?;
            *slot = fresh;
            return Some(slot);
        }
        let i = self.next_evict % MAX_METER_SLOTS;
        self.next_evict = self.next_evict.wrapping_add(1);
        let slot = self.entries.get_mut(i)?;
        *slot = fresh;
        Some(slot)
    }

    fn write(&mut self, group: i32, slot: i32, generic: i32, gr_db: f32, level_lin: f32) {
        if let Some(entry) = self.find_or_alloc(Self::address_key(group, slot, generic)) {
            entry.gr_db = gr_db;
            entry.level_lin = level_lin;
        }
    }

    /// Gain reduction in dB (`<= 0.0`) for an effect slot.
    #[must_use]
    pub fn gain_reduction_db(&self, group: i32, slot: i32, generic: i32) -> f32 {
        let key = Self::address_key(group, slot, generic);
        self.entries
            .iter()
            .find(|e| e.active && e.key == key)
            .map_or(0.0, |e| e.gr_db)
    }

    /// Normalized `0..=1_000_000` meter value (`kind == 1` => FX gain reduction).
    #[must_use]
    pub fn meter_value(&self, group: i32, slot: i32, kind: i32, generic: i32) -> i32 {
        let key = Self::address_key(group, slot, generic);
        let Some(e) = self.entries.iter().find(|e| e.active && e.key == key) else {
            return 0;
        };
        let norm = if kind == 1 {
            ((-e.gr_db) / 24.0).clamp(0.0, 1.0)
        } else {
            e.level_lin.clamp(0.0, 1.0)
        };
        (norm * 1_000_000.0).round() as i32
    }
}

/// Extracts `(threshold_db, ratio, attack_ms, release_ms, makeup_db)` from dynamics effects.
pub fn dynamics_params(effect: &ir::Effect) -> Option<(f32, f32, f32, f32, f32)> {
    match &effect.kind {
        ir::EffectKind::Compressor(c) => Some((
            c.threshold_db,
            c.ratio.max(1.0),
            c.attack_ms,
            c.release_ms,
            c.makeup(),
        )),
        ir::EffectKind::Limiter(l) => Some((
            l.ceiling_db - l.input_db.max(0.0),
            20.0,
            l.attack_ms.max(0.5),
            l.release_ms,
            0.0,
        )),
        _ => None,
    }
}
