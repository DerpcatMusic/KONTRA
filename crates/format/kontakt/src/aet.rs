//! Decoder for Kontakt AET / DYX (`0x1b`, `0x26`, `0x27`) spectral morph chunks.
//!
//! Extracts structured spectral fingerprint layers (`DyxMorphMap` /
//! `SpectralFingerprint`) from `StructuredObject` payloads and nested layer
//! children, resampling arbitrary FFT/cepstral bin curves onto 16-band ERB
//! log-magnitude spectral envelopes (`bands_db: [f32; 16]`).

use ni_file::kontakt::{Chunk, StructuredObject};

pub(crate) const AET_LAYER: u16 = 0x1b;
pub(crate) const DYX_MORPH_GROUP: u16 = 0x26;
pub(crate) const DYX_MORPH_MAP: u16 = 0x27;

/// Canonical ERB band count matching `kontra_dsp_filter::SPECTRAL_BANDS`.
pub(crate) const SPECTRAL_BANDS: usize = 16;

/// One decoded spectral fingerprint layer (velocity or articulation anchor).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpectralFingerprint {
    pub layer_index: u16,
    pub velocity_lo: u8,
    pub velocity_hi: u8,
    /// 16-band ERB log-magnitude spectral envelope in dB (`-24.0..=+24.0`).
    pub bands_db: [f32; SPECTRAL_BANDS],
}

/// Decoded AET / DYX morph map carrying ordered spectral fingerprint layers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DyxMorphMap {
    pub version: Option<u16>,
    pub layers: Vec<SpectralFingerprint>,
}

/// Decoded AET / DYX chunk extracted from program or group children.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AetChunk {
    pub id: u16,
    pub version: Option<u16>,
    pub payload_bytes: usize,
    pub non_empty: bool,
    pub morph_map: Option<DyxMorphMap>,
}

/// Resamples a decoded slice of bin values (either linear magnitudes `>= 0` or
/// dB values in `-80..=40`) onto a zero-mean 16-band ERB dB envelope.
fn resample_bins_to_erb_db(raw: &[f32]) -> Option<[f32; SPECTRAL_BANDS]> {
    if raw.len() < 4 {
        return None;
    }
    let mut db_vals: Vec<f32> = Vec::with_capacity(raw.len());
    let all_non_neg = raw.iter().all(|&v| (0.0..=64.0).contains(&v));
    let has_small_mag = raw.iter().any(|&v| v > 1e-6 && v < 1.5);
    let treat_as_linear = all_non_neg && has_small_mag && raw.iter().all(|&v| v <= 8.0);
    for &v in raw {
        let db = if treat_as_linear {
            20.0 * v.max(1e-4).log10()
        } else {
            v.clamp(-48.0, 24.0)
        };
        db_vals.push(db);
    }
    let mean = db_vals.iter().sum::<f32>() / db_vals.len() as f32;
    let last = (db_vals.len() - 1) as f32;
    let mut out = [0.0f32; SPECTRAL_BANDS];
    for (i, dst) in out.iter_mut().enumerate() {
        // Log-frequency index mapping across FFT/cepstral bins onto 16 ERB bands.
        let norm = i as f32 / (SPECTRAL_BANDS - 1) as f32;
        let warped = (norm * norm * 0.65 + norm * 0.35) * last;
        let lo = (warped.floor() as usize).min(db_vals.len() - 1);
        let hi = (lo + 1).min(db_vals.len() - 1);
        let frac = warped - lo as f32;
        let a = db_vals.get(lo).copied().unwrap_or(0.0);
        let b = db_vals.get(hi).copied().unwrap_or(a);
        let interp = a + (b - a) * frac;
        *dst = (interp - mean).clamp(-24.0, 24.0);
    }
    Some(out)
}

/// Scans a byte payload for a contiguous run of at least 4 plausible finite `f32`
/// spectral bin values (little-endian), returning the longest valid run.
fn extract_float_profile(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() < 16 {
        return None;
    }
    let mut best: Vec<f32> = Vec::new();
    for align in 0..4 {
        let mut cur: Vec<f32> = Vec::new();
        for &raw in bytes.get(align..).unwrap_or_default().as_chunks::<4>().0 {
            let v = f32::from_le_bytes(raw);
            let plausible =
                v.is_finite() && (-80.0..=40.0).contains(&v) && (v == 0.0 || v.abs() >= 1e-5);
            if plausible {
                cur.push(v);
            } else if cur.len() > best.len() && cur.iter().any(|&x| x.abs() > 1e-4) {
                best = std::mem::take(&mut cur);
            } else {
                cur.clear();
            }
        }
        if cur.len() > best.len() && cur.iter().any(|&x| x.abs() > 1e-4) {
            best = cur;
        }
    }
    (best.len() >= 4).then_some(best)
}

/// Extracts spectral fingerprint layers recursively from an AET/DYX `StructuredObject`.
fn decode_object_layers(object: &StructuredObject, out: &mut Vec<SpectralFingerprint>) {
    // 1. Recurse into nested layer / group children (`0x1b`, `0x26`, `0x27`).
    for child in &object.children {
        if matches!(child.id, AET_LAYER | DYX_MORPH_GROUP | DYX_MORPH_MAP)
            && let Ok(sub) = StructuredObject::try_from(child)
        {
            decode_object_layers(&sub, out);
        }
    }

    // 2. Decode spectral bin profile from this object's public or private payload.
    let profile = extract_float_profile(&object.public_data)
        .or_else(|| extract_float_profile(&object.private_data));
    if let Some(raw) = profile
        && let Some(bands_db) = resample_bins_to_erb_db(&raw)
    {
        let idx = out.len() as u16;
        out.push(SpectralFingerprint {
            layer_index: idx,
            velocity_lo: 0,
            velocity_hi: 127,
            bands_db,
        });
    }
}

/// Assigns evenly partitioned velocity ranges across decoded layers when explicit
/// per-layer velocity bounds were not stored in the chunk header.
fn assign_velocity_ranges(layers: &mut [SpectralFingerprint]) {
    let n = layers.len();
    if n <= 1 {
        return;
    }
    for (i, layer) in layers.iter_mut().enumerate() {
        layer.layer_index = i as u16;
        let lo = (i * 128) / n;
        let hi = (((i + 1) * 128) / n).saturating_sub(1).max(lo).min(127);
        layer.velocity_lo = lo as u8;
        layer.velocity_hi = hi as u8;
    }
}

/// Inspects and decodes an AET/DYX chunk (`0x1b`, `0x26`, or `0x27`), returning
/// `None` for any unrelated chunk ID.
pub(crate) fn parse_chunk(chunk: &Chunk) -> Option<AetChunk> {
    if !matches!(chunk.id, AET_LAYER | DYX_MORPH_GROUP | DYX_MORPH_MAP) {
        return None;
    }
    let structured = StructuredObject::try_from(chunk).ok();
    let version = structured.as_ref().map(|o| o.version);
    let non_empty = !chunk.data.is_empty() && chunk.data.iter().any(|&b| b != 0);

    let mut layers = Vec::new();
    if let Some(obj) = structured.as_ref() {
        decode_object_layers(obj, &mut layers);
    } else if let Some(raw) = extract_float_profile(&chunk.data)
        && let Some(bands_db) = resample_bins_to_erb_db(&raw)
    {
        layers.push(SpectralFingerprint {
            layer_index: 0,
            velocity_lo: 0,
            velocity_hi: 127,
            bands_db,
        });
    }
    assign_velocity_ranges(&mut layers);

    let morph_map = (!layers.is_empty()).then_some(DyxMorphMap { version, layers });

    Some(AetChunk {
        id: chunk.id,
        version,
        payload_bytes: chunk.data.len(),
        non_empty,
        morph_map,
    })
}

/// Collects any AET/DYX child chunks on `object`.
pub(crate) fn collect(object: &StructuredObject) -> Vec<AetChunk> {
    object.children.iter().filter_map(parse_chunk).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_structured(version: u16, public: &[u8], children: &[Chunk]) -> Vec<u8> {
        // Ni-file StructuredObject wire layout:
        // [0] u8=1 (structured), [1..3] u16 version LE,
        // u32 private_len=0, u32 public_len LE + public,
        // u32 children_byte_len LE + children (u16 id, u32 len, data)...
        let mut child_bytes = Vec::new();
        for c in children {
            child_bytes.extend_from_slice(&c.id.to_le_bytes());
            child_bytes.extend_from_slice(&(c.data.len() as u32).to_le_bytes());
            child_bytes.extend_from_slice(&c.data);
        }
        let mut out = Vec::new();
        out.push(1u8);
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // private_len
        out.extend_from_slice(&(public.len() as u32).to_le_bytes());
        out.extend_from_slice(public);
        out.extend_from_slice(&(child_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&child_bytes);
        out
    }

    #[test]
    fn parses_dyx_morph_group_and_map_chunks_without_unknown_fallback() {
        let map = Chunk {
            id: DYX_MORPH_MAP,
            data: vec![0, 0x10, 0, 4, 0, 0, 0, 1, 2, 3, 4],
        };
        let parsed = parse_chunk(&map);
        assert_eq!(
            parsed,
            Some(AetChunk {
                id: DYX_MORPH_MAP,
                version: Some(0x10),
                payload_bytes: 11,
                non_empty: true,
                morph_map: None,
            })
        );
        let unrelated = Chunk {
            id: 0x33,
            data: vec![1, 2, 3],
        };
        assert_eq!(parse_chunk(&unrelated), None);
    }

    #[test]
    fn decodes_multi_layer_spectral_fingerprints_into_dyx_morph_map() {
        let mut layer_a_bytes = Vec::new();
        let mut layer_b_bytes = Vec::new();
        for i in 0..16 {
            let t = i as f32 / 15.0;
            // Layer A: dark (strong lows, rolling off highs)
            let db_a = 10.0 - 20.0 * t;
            // Layer B: bright (rising highs)
            let db_b = -10.0 + 20.0 * t;
            layer_a_bytes.extend_from_slice(&db_a.to_le_bytes());
            layer_b_bytes.extend_from_slice(&db_b.to_le_bytes());
        }
        let child_a = Chunk {
            id: AET_LAYER,
            data: encode_structured(0x10, &layer_a_bytes, &[]),
        };
        let child_b = Chunk {
            id: AET_LAYER,
            data: encode_structured(0x10, &layer_b_bytes, &[]),
        };
        let map_chunk = Chunk {
            id: DYX_MORPH_MAP,
            data: encode_structured(0x10, &[], &[child_a, child_b]),
        };

        let parsed = parse_chunk(&map_chunk).expect("should parse DYX_MORPH_MAP");
        let mm = parsed.morph_map.expect("should decode morph map layers");
        assert_eq!(mm.layers.len(), 2);
        assert_eq!(mm.layers[0].velocity_lo, 0);
        assert_eq!(mm.layers[0].velocity_hi, 63);
        assert_eq!(mm.layers[1].velocity_lo, 64);
        assert_eq!(mm.layers[1].velocity_hi, 127);
        // Layer A has higher low-band energy than high-band energy; Layer B is the inverse.
        assert!(mm.layers[0].bands_db[0] > mm.layers[0].bands_db[SPECTRAL_BANDS - 1] + 10.0);
        assert!(mm.layers[1].bands_db[SPECTRAL_BANDS - 1] > mm.layers[1].bands_db[0] + 10.0);
    }
}
