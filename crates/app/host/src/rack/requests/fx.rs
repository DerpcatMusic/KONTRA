use super::*;

fn base_filter(ladder: ir::Ladder) -> ir::EffectKind {
    ir::EffectKind::Filter(ir::Filter {
        pass: ir::Pass::Low,
        hz: 20_000.0,
        stages: 0,
        ladder: Some(ladder),
        damping: [2.0; 3],
        gain: 1.0,
        octaves: 9.965_784,
        q_octaves: 0.0,
        band_2v1: false,
    })
}

pub(super) fn build_uvi_effect(effect_type: &str) -> (ir::Effect, Option<ir::KnobModel>) {
    #[cfg(feature = "compat")]
    if let Some(pair) = kontra_format_uvi::build_effect_by_type(effect_type) {
        return pair;
    }
    let kind = match effect_type.to_ascii_lowercase().as_str() {
        "onepole" => base_filter(ir::Ladder::OnePole),
        "ms20" => base_filter(ir::Ladder::SallenKey {
            morph: 1.0,
            curve: [2.065_561, 1.749_079],
        }),
        "combfilter" => ir::EffectKind::Comb(ir::Comb {
            hz: 440.0,
            feedback: 0.0,
            forward: false,
            octaves: 9.965_784,
        }),
        "gain" | "gainmatrix" => ir::EffectKind::Gain(1.0),
        _ => ir::EffectKind::Other,
    };
    (
        ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        },
        None,
    )
}

fn target_rack_at(target: EffectTarget) -> Option<ir::RackAt> {
    match target {
        EffectTarget::Keygroup(g) => Some(ir::RackAt::Group(g)),
        EffectTarget::Bus(0) => Some(ir::RackAt::MainBus),
        EffectTarget::Bus(b) => u8::try_from(b - 1).ok().map(ir::RackAt::Bus),
        EffectTarget::Program => Some(ir::RackAt::Inserts),
    }
}

fn inserts_mut(plan: &mut Plan, target: EffectTarget) -> Option<&mut Vec<Option<ir::Effect>>> {
    match target {
        EffectTarget::Keygroup(g) => plan.groups.get_mut(g as usize).map(|g| &mut g.inserts),
        EffectTarget::Bus(b) => plan.buses.get_mut(b as usize).map(|b| &mut b.inserts),
        EffectTarget::Program => Some(&mut plan.inserts),
    }
}

fn push_unique(list: &mut Vec<usize>, idx: usize) {
    if !list.contains(&idx) {
        list.push(idx);
    }
}

pub(super) fn mark_effect_target_dirty(
    target: EffectTarget,
    program_dirty: &mut bool,
    dirty_buses: &mut Vec<usize>,
    dirty_groups: &mut Vec<usize>,
) {
    match target {
        EffectTarget::Keygroup(g) => push_unique(dirty_groups, g as usize),
        EffectTarget::Bus(b) => push_unique(dirty_buses, b as usize),
        EffectTarget::Program => *program_dirty = true,
    }
}

fn sync_slot_models(
    models: &mut Vec<(ir::RackAt, u8, ir::KnobModel)>,
    at: ir::RackAt,
    op: &EffectOp,
    inserted: Option<(usize, ir::KnobModel)>,
    prev_len: usize,
) {
    match *op {
        EffectOp::Insert { index, .. } => {
            let pos = usize::from(index).min(prev_len);
            for (m_at, slot, _) in models.iter_mut() {
                if *m_at == at && usize::from(*slot) >= pos {
                    *slot = slot.saturating_add(1);
                }
            }
            if let Some((slot_idx, model)) = inserted
                && let Ok(slot_u8) = u8::try_from(slot_idx)
            {
                models.push((at, slot_u8, model));
            }
        }
        EffectOp::Remove { index } => {
            let pos = usize::from(index);
            if pos < prev_len {
                models.retain(|(m_at, slot, _)| !(*m_at == at && usize::from(*slot) == pos));
                for (m_at, slot, _) in models.iter_mut() {
                    if *m_at == at && usize::from(*slot) > pos {
                        *slot = slot.saturating_sub(1);
                    }
                }
            }
        }
        EffectOp::Move { from, to } => {
            let (f, t) = (usize::from(from), usize::from(to));
            if f < prev_len && t < prev_len && f != t {
                for (_, slot, _) in models.iter_mut().filter(|(m_at, ..)| *m_at == at) {
                    let s = usize::from(*slot);
                    let next = match s {
                        _ if s == f => t,
                        _ if f < t && s > f && s <= t => s - 1,
                        _ if t < f && s >= t && s < f => s + 1,
                        _ => s,
                    };
                    if let Ok(next_u8) = u8::try_from(next) {
                        *slot = next_u8;
                    }
                }
            }
        }
    }
}

fn mutate_insert_vec(
    inserts: &mut Vec<Option<ir::Effect>>,
    op: EffectOp,
) -> (bool, Option<(usize, ir::KnobModel)>) {
    match op {
        EffectOp::Insert { index, effect_type } => {
            let pos = usize::from(index).min(inserts.len());
            let (effect, model) = build_uvi_effect(effect_type.as_str());
            inserts.insert(pos, Some(effect));
            (true, model.map(|m| (pos, m)))
        }
        EffectOp::Remove { index } if usize::from(index) < inserts.len() => {
            inserts.remove(usize::from(index));
            (true, None)
        }
        EffectOp::Move { from, to }
            if usize::from(from) < inserts.len()
                && usize::from(to) < inserts.len()
                && from != to =>
        {
            let item = inserts.remove(usize::from(from));
            inserts.insert(usize::from(to), item);
            (true, None)
        }
        _ => (false, None),
    }
}

pub(super) fn apply_effect_chain(
    plan: &mut Plan,
    target: EffectTarget,
    op: EffectOp,
    program_dirty: &mut bool,
    dirty_buses: &mut Vec<usize>,
    dirty_groups: &mut Vec<usize>,
) {
    let Some(inserts) = inserts_mut(plan, target) else {
        return;
    };
    let prev_len = inserts.len();
    let (changed, inserted) = mutate_insert_vec(inserts, op);
    if changed {
        if let Some(at) = target_rack_at(target) {
            sync_slot_models(&mut plan.slot_models, at, &op, inserted, prev_len);
        }
        mark_effect_target_dirty(target, program_dirty, dirty_buses, dirty_groups);
    }
}

fn set_model_param(
    model: &mut ir::KnobModel,
    name: &str,
    value: f32,
    effect: &mut ir::Effect,
) -> bool {
    #[cfg(feature = "compat")]
    {
        let Some(idx) = kontra_format_uvi::attr_index_for(model, name) else {
            return false;
        };
        let mut saved = model.saved.to_vec();
        let Some(slot) = saved.get_mut(idx) else {
            return false;
        };
        *slot = value;
        let Some(built) = ir::model(model.id).and_then(|m| m.build_effect(&saved, effect)) else {
            return false;
        };
        model.saved = saved.into();
        *effect = built;
        true
    }
    #[cfg(not(feature = "compat"))]
    {
        let _ = (model, name, value, effect);
        false
    }
}

pub(super) fn apply_effect_param(
    plan: &mut Plan,
    target: EffectTarget,
    slot: u16,
    name: &str,
    value: f64,
) -> bool {
    let slot_idx = usize::from(slot);
    let slot_models = &mut plan.slot_models;
    let effect = match target {
        EffectTarget::Keygroup(g) => plan
            .groups
            .get_mut(g as usize)
            .and_then(|g| g.inserts.get_mut(slot_idx)),
        EffectTarget::Bus(b) => plan
            .buses
            .get_mut(b as usize)
            .and_then(|b| b.inserts.get_mut(slot_idx)),
        EffectTarget::Program => plan.inserts.get_mut(slot_idx),
    }
    .and_then(Option::as_mut);
    let Some(effect) = effect else {
        return false;
    };
    if name == "Bypass" {
        effect.bypass = value != 0.0;
        return true;
    }
    if name == "Volume"
        && let ir::EffectKind::Gain(g) = &mut effect.kind
    {
        *g = (value as f32).max(0.0);
        return true;
    }
    if let Some(at) = target_rack_at(target)
        && let Ok(slot_u8) = u8::try_from(slot_idx)
        && let Some((_, _, model)) = slot_models
            .iter_mut()
            .find(|(m_at, s, _)| *m_at == at && *s == slot_u8)
        && set_model_param(model, name, value as f32, effect)
    {
        return true;
    }
    match (&mut effect.kind, name) {
        (ir::EffectKind::Filter(f), "Freq") => f.hz = (value as f32).clamp(20.0, 20_000.0),
        (ir::EffectKind::Filter(f), "Mode") => {
            f.pass = if (value - 1.0).abs() < 0.5 {
                ir::Pass::High
            } else {
                ir::Pass::Low
            };
        }
        (ir::EffectKind::Filter(f), "Q") => {
            f.damping = [2.0 * (1.0 - (value as f32).clamp(0.0, 1.0)); 3]
        }
        (ir::EffectKind::Filter(f), "Morph") => {
            if let Some(ir::Ladder::SallenKey { morph, .. }) = &mut f.ladder {
                *morph = (value as f32).clamp(0.0, 1.0);
            } else {
                return false;
            }
        }
        (ir::EffectKind::Filter(f), "ReferenceVoltage") => f.gain = (value as f32).max(0.01),
        (ir::EffectKind::Comb(c), "Freq") => {
            c.hz = (value as f32).clamp(ir::COMB_LOWEST_HZ, 20_000.0)
        }
        (ir::EffectKind::Comb(c), "Q") => c.feedback = (value as f32).clamp(0.0, 0.999),
        (ir::EffectKind::Comb(c), "Mode") => c.forward = (value - 1.0).abs() < 0.5,
        _ => return false,
    }
    true
}

/// Scans RIFF/RF64 WAV chunk headers for a `cue ` chunk and returns `(start, len)` intervals.
pub(super) fn probe_wav_cues(sample: &ir::Sample) -> Vec<(u64, u64)> {
    let Ok(file) = std::fs::File::open(&sample.file) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    let available = meta.len().saturating_sub(sample.offset);
    let len = sample.len.unwrap_or(available).min(available);
    if len < 12 {
        return Vec::new();
    }
    let reader = TransformedReader::new(
        SliceReader::new(file, sample.offset, len),
        sample.offset,
        sample.keystream.as_ref(),
    );
    let mut head = [0u8; 12];
    if reader.read_exact_at(0, &mut head).is_err()
        || !matches!(&head[..4], b"RIFF" | b"RF64")
        || &head[8..12] != b"WAVE"
    {
        return Vec::new();
    }
    let (mut pos, mut hdr) = (12u64, [0u8; 8]);
    for _ in 0..256 {
        if pos.saturating_add(8) > len || reader.read_exact_at(pos, &mut hdr).is_err() {
            break;
        }
        let size = u64::from(u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]));
        let data_pos = pos + 8;
        if &hdr[..4] == b"cue " && size >= 4 && data_pos.saturating_add(size) <= len {
            let mut buf = vec![
                0u8;
                usize::try_from(size)
                    .unwrap_or(0)
                    .min(4 + MAX_INLINE_SLICES * 24)
            ];
            if reader.read_exact_at(data_pos, &mut buf).is_ok()
                && let Some(c_bytes) = buf.get(0..4).and_then(|s| <[u8; 4]>::try_from(s).ok())
            {
                let max =
                    (u32::from_le_bytes(c_bytes) as usize).min(buf.len().saturating_sub(4) / 24);
                let mut pts: Vec<u64> = (0..max)
                    .filter_map(|i| {
                        let off = 4 + i * 24 + 20;
                        let bytes: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
                        Some(u64::from(u32::from_le_bytes(bytes)).min(sample.frames))
                    })
                    .collect();
                pts.sort_unstable();
                pts.dedup();
                return pts
                    .iter()
                    .enumerate()
                    .map(|(i, &start)| {
                        (
                            start,
                            pts.get(i + 1)
                                .copied()
                                .unwrap_or(sample.frames)
                                .saturating_sub(start),
                        )
                    })
                    .collect();
            }
            break;
        }
        match data_pos.checked_add(size.saturating_add(size & 1)) {
            Some(next) if next > pos => pos = next,
            _ => break,
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_rack_at_maps_bus_zero_to_main_bus() {
        assert_eq!(
            target_rack_at(EffectTarget::Bus(0)),
            Some(ir::RackAt::MainBus)
        );
        assert_eq!(
            target_rack_at(EffectTarget::Bus(1)),
            Some(ir::RackAt::Bus(0))
        );
        assert_eq!(
            target_rack_at(EffectTarget::Keygroup(4)),
            Some(ir::RackAt::Group(4))
        );
        assert_eq!(
            target_rack_at(EffectTarget::Program),
            Some(ir::RackAt::Inserts)
        );
    }
}
