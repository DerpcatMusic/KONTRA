//! Parser for Kontakt AET / DYX (`0x1b`, `0x26`, `0x27`) spectral morph chunks.
//!
//! `model/ir` does not yet store spectral fingerprint tables (`ir::DyxMorphMap`),
//! so these readers validate and extract structured layer/map metadata cleanly
//! without falling through to generic `ignored chunk` warnings, while keeping
//! an explicit audible diagnostic when non-empty morph layers are present.

use ni_file::kontakt::{Chunk, StructuredObject};

pub(crate) const AET_LAYER: u16 = 0x1b;
pub(crate) const DYX_MORPH_GROUP: u16 = 0x26;
pub(crate) const DYX_MORPH_MAP: u16 = 0x27;

/// Decoded AET / DYX chunk metadata extracted from program or group children.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AetChunk {
    pub id: u16,
    pub version: Option<u16>,
    pub payload_bytes: usize,
    pub non_empty: bool,
}

/// Inspects an AET/DYX chunk (`0x1b`, `0x26`, or `0x27`), returning `None` for
/// any unrelated chunk ID.
pub(crate) fn parse_chunk(chunk: &Chunk) -> Option<AetChunk> {
    if !matches!(chunk.id, AET_LAYER | DYX_MORPH_GROUP | DYX_MORPH_MAP) {
        return None;
    }
    let version = StructuredObject::try_from(chunk).ok().map(|o| o.version);
    let non_empty = !chunk.data.is_empty() && chunk.data.iter().any(|&b| b != 0);
    Some(AetChunk {
        id: chunk.id,
        version,
        payload_bytes: chunk.data.len(),
        non_empty,
    })
}

/// Collects any AET/DYX child chunks on `object`.
pub(crate) fn collect(object: &StructuredObject) -> Vec<AetChunk> {
    object.children.iter().filter_map(parse_chunk).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
            })
        );
        let unrelated = Chunk {
            id: 0x33,
            data: vec![1, 2, 3],
        };
        assert_eq!(parse_chunk(&unrelated), None);
    }
}
