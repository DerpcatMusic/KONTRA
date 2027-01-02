use std::io::{Cursor, Read, Write};

use super::{BParSrcMode, BParamArrayBParFX8};
use crate::read_bytes::ReadBytesExt;
use crate::{kontakt::Chunk, Error};

/// Compact group snapshot v1..=v4. Group IDs are the enclosing array indices.
/// Unknown public/source values and the trailing flag are retained verbatim.
#[derive(Debug)]
pub struct GroupSnapshot {
    pub version: u16,
    pub public_data: [u8; 24],
    pub source_data: Vec<u8>,
    pub fx: BParamArrayBParFX8,
    pub internal: BParamArrayBParFX8,
    pub external: BParamArrayBParFX8,
    pub trailing_flag: u8,
    /// v4 appends eight opaque bytes after the selection flag.
    pub trailing_data: Vec<u8>,
}

fn bytes<const N: usize>(reader: &mut impl Read) -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn array(reader: &mut Cursor<&[u8]>, count: u32, id: u16) -> Result<BParamArrayBParFX8, Error> {
    if reader.get_ref().get(reader.position() as usize) != Some(&0) {
        return Err(Error::Static("Unsupported structured group snapshot array"));
    }
    let array = BParamArrayBParFX8::read_snapshot(reader, count)?;
    if array.items.iter().flatten().any(|c| c.id != id) {
        return Err(Error::Static("Incorrect group snapshot slot object"));
    }
    Ok(array)
}

/// Presence-only encoding used by native group modulator chunks (0x3B/0x3C).
fn write_array(array: &BParamArrayBParFX8, writer: &mut impl Write) -> Result<(), Error> {
    writer.write_all(&[0])?;
    writer.write_all(&array.version.to_le_bytes())?;
    if array.version == 0x13 {
        writer.write_all(&(array.items.len() as u32).to_le_bytes())?;
    }
    for slot in &array.items {
        writer.write_all(&[u8::from(slot.is_some())])?;
        if let Some(chunk) = slot {
            chunk.write(&mut *writer)?;
        }
    }
    Ok(())
}

/// Snapshot-context encoding: v0x11 slots carry their opaque u32 slot word.
fn write_snapshot_array(array: &BParamArrayBParFX8, writer: &mut impl Write) -> Result<(), Error> {
    writer.write_all(&[0])?;
    writer.write_all(&array.version.to_le_bytes())?;
    if array.version == 0x13 {
        writer.write_all(&(array.items.len() as u32).to_le_bytes())?;
    }
    for (slot, chunk) in array.items.iter().enumerate() {
        writer.write_all(&[u8::from(chunk.is_some())])?;
        if array.version == 0x11 {
            let word = array
                .slot_words
                .get(slot)
                .ok_or(Error::Static("Missing v0x11 snapshot slot word"))?;
            writer.write_all(&word.to_le_bytes())?;
        }
        if let Some(chunk) = chunk {
            chunk.write(&mut *writer)?;
        }
    }
    Ok(())
}

// Native compact v4/mode9 ends at 99 bytes; other records retain two extra bytes.
fn source_data(reader: &mut Cursor<&[u8]>, version: u16) -> Result<Vec<u8>, Error> {
    let start = reader.position() as usize;
    let source = BParSrcMode::read(&mut *reader)?;
    if !(version == 4 && source.version == 0x106 && source.mode == 9) {
        bytes::<2>(reader)?;
    }
    Ok(reader.get_ref()[start..reader.position() as usize].to_vec())
}

impl GroupSnapshot {
    /// The source record alone, as a group holds it (`Group::set_source_record`):
    /// without the two bytes most snapshot records keep after it.
    pub fn source_record(&self) -> Result<&[u8], Error> {
        let source = BParSrcMode::read(&mut Cursor::new(self.source_data.as_slice()))?;
        self.source_data
            .get(..usize::from(source.bytes))
            .ok_or(Error::Static("Truncated group snapshot source"))
    }

    /// The internal (0x3B) and external (0x3C) modulator arrays as the group
    /// chunks that hold them: the snapshot saves the same parameter arrays.
    pub fn modulator_chunks(&self) -> Result<[Chunk; 2], Error> {
        let chunk = |id, array: &BParamArrayBParFX8| -> Result<Chunk, Error> {
            let mut data = Vec::new();
            write_array(array, &mut data)?;
            Ok(Chunk { id, data })
        };
        Ok([chunk(0x3b, &self.internal)?, chunk(0x3c, &self.external)?])
    }

    pub(crate) fn read(reader: &mut Cursor<&[u8]>) -> Result<Self, Error> {
        let header = bytes::<3>(reader)?;
        if header[0] != 0 || header[2] != 0 || !(1..=4).contains(&header[1]) {
            return Err(Error::Static("Unsupported compact group snapshot version"));
        }
        let version = u16::from_le_bytes([header[1], header[2]]);
        let public_data = bytes(reader)?;
        let fx = array(reader, 8, 0x25)?;
        let at = reader.position();
        let source_data = source_data(reader, version).map_err(|error| {
            Error::context(format!("Compact group source at offset {at}"), error)
        })?;
        let internal = array(reader, 16, 0x0d)?;
        let mut header = reader.clone();
        header.read_u8()?;
        let external_count = if header.read_u16_le()? == 0x13 {
            header.read_u32_le()?
        } else {
            32
        };
        if !matches!(external_count, 32 | 64) {
            return Err(Error::Static(
                "Unsupported group snapshot external slot count",
            ));
        }
        let external = array(reader, external_count, 0x0c)?;
        let trailing_flag = if version >= 2 {
            bytes::<1>(reader)?[0]
        } else {
            0
        };
        if trailing_flag > 1 {
            return Err(Error::Static("Invalid group snapshot trailing flag"));
        }
        let trailing_data = if version == 4 {
            bytes::<8>(reader)?.to_vec()
        } else {
            Vec::new()
        };
        Ok(Self {
            version,
            public_data,
            source_data,
            fx,
            internal,
            external,
            trailing_flag,
            trailing_data,
        })
    }

    /// Write the decoded record without modifying unknown state or slot data.
    pub fn write(&self, mut writer: impl Write) -> Result<(), Error> {
        if !matches!(self.version, 1..=4)
            || !matches!(self.external.items.len(), 32 | 64)
            || self.external.version != 0x13 && self.external.items.len() != 32
        {
            return Err(Error::Static("Invalid group snapshot version/capacity"));
        }
        for (array, count, id) in [
            (&self.fx, 8, 0x25),
            (&self.internal, 16, 0x0d),
            (&self.external, self.external.items.len(), 0x0c),
        ] {
            if array.items.len() != count
                || !matches!(array.version, 0x10..=0x13)
                || array.items.iter().flatten().any(|c| c.id != id)
                || array.version == 0x11 && array.slot_words.len() != count
            {
                return Err(Error::Static("Invalid group snapshot slot shape"));
            }
        }
        let mut source = Cursor::new(self.source_data.as_slice());
        source_data(&mut source, self.version)?;
        if source.position() as usize != self.source_data.len()
            || self.trailing_data.len() != if self.version == 4 { 8 } else { 0 }
            || self.trailing_flag > 1
            || self.version == 1 && self.trailing_flag != 0
        {
            return Err(Error::Static("Invalid group snapshot opaque state"));
        }
        writer.write_all(&[0])?;
        writer.write_all(&self.version.to_le_bytes())?;
        writer.write_all(&self.public_data)?;
        write_snapshot_array(&self.fx, &mut writer)?;
        writer.write_all(&self.source_data)?;
        write_snapshot_array(&self.internal, &mut writer)?;
        write_snapshot_array(&self.external, &mut writer)?;
        if self.version >= 2 {
            writer.write_all(&[self.trailing_flag])?;
        }
        writer.write_all(&self.trailing_data)?;
        Ok(())
    }

    /// Standard modulator array chunks accepted by the existing group reader.
    pub fn modulation_chunks(&self) -> Result<[Chunk; 2], Error> {
        let mut internal = Vec::new();
        write_array(&self.internal, &mut internal)?;
        let mut external = Vec::new();
        write_array(&self.external, &mut external)?;
        Ok([
            Chunk {
                id: 0x3b,
                data: internal,
            },
            Chunk {
                id: 0x3c,
                data: external,
            },
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_v4_preserves_mode_dependent_sources_and_counted_slots() {
        let empty = |count| BParamArrayBParFX8 {
            version: 0x13,
            items: (0..count).map(|_| None).collect(),
            slot_words: Vec::new(),
        };
        for (mode, length) in [(3u32, 32), (9, 99)] {
            let mut source_data = vec![0x42; length];
            source_data[..3].copy_from_slice(&[0, 6, 1]);
            source_data[3..7].copy_from_slice(&mode.to_le_bytes());
            for at in [11, 16, 29] {
                source_data[at] = 0;
            }
            if mode == 9 {
                source_data[54] = 0;
            }
            let mut record = GroupSnapshot {
                version: 4,
                public_data: [0x39; 24],
                source_data,
                fx: empty(8),
                internal: empty(16),
                external: empty(64),
                trailing_flag: 1,
                trailing_data: vec![0x57; 8],
            };
            record.external.items[63] = Some(Chunk {
                id: 0x0c,
                data: b"authored opaque high assignment".to_vec(),
            });
            let mut original = Vec::new();
            record.write(&mut original).unwrap();
            let decoded = GroupSnapshot::read(&mut Cursor::new(original.as_slice())).unwrap();
            assert_eq!(decoded.source_data.len(), length);
            assert_eq!(decoded.external.items.len(), 64);
            assert!(decoded.external.items[63].is_some());
            let mut rewritten = Vec::new();
            decoded.write(&mut rewritten).unwrap();
            assert_eq!(rewritten, original);
            for end in 0..original.len() {
                assert!(GroupSnapshot::read(&mut Cursor::new(&original[..end])).is_err());
            }
            record.source_data[3..7].copy_from_slice(&10u32.to_le_bytes());
            assert!(record.write(Vec::new()).is_err());
            record.source_data[3..7].copy_from_slice(&mode.to_le_bytes());
            record.source_data.pop();
            assert!(record.write(Vec::new()).is_err());
        }
    }

    #[test]
    fn compact_group_roundtrip_preserves_opaque_fields_and_rejects_bad_bounds() {
        let empty = |count| BParamArrayBParFX8 {
            version: 0x12,
            items: (0..count).map(|_| None).collect(),
            slot_words: Vec::new(),
        };
        let mut record = GroupSnapshot {
            version: 2,
            public_data: [0x39; 24],
            source_data: vec![0x42; 32],
            fx: empty(8),
            internal: empty(16),
            external: empty(32),
            trailing_flag: 1,
            trailing_data: Vec::new(),
        };
        record.source_data[..3].copy_from_slice(&[0, 2, 1]);
        record.source_data[3..7].copy_from_slice(&3u32.to_le_bytes());
        for at in [11, 16, 29] {
            record.source_data[at] = 0;
        }
        record.internal.items[3] = Some(Chunk {
            id: 0x0d,
            data: b"authored opaque modulator".to_vec(),
        });
        // Native groups keep a source record after either value of this flag.
        let mut private = Vec::new();
        for _ in 0..136 {
            private.extend_from_slice(&8u32.to_le_bytes());
            private.extend_from_slice(&[0; 8]);
        }
        private.extend_from_slice(&[0; 24]);
        write_array(&record.fx, &mut private).unwrap();
        let flag_offset = private.len();
        private.push(0);
        private.extend_from_slice(&record.source_data);
        let mut native = super::super::Group(crate::kontakt::StructuredObject {
            version: 1,
            public_data: Vec::new(),
            private_data: private,
            children: Vec::new(),
        });
        for flag in [0, 1] {
            native.0.private_data[flag_offset] = flag;
            assert_eq!(
                native.source_state().unwrap().as_slice(),
                record.source_data
            );
        }
        native.0.private_data[flag_offset] = 2;
        assert!(native.source_state().is_err());
        native.0.private_data[flag_offset] = 0;
        native.0.private_data.pop();
        assert!(native.source_state().is_err());

        let mut original = Vec::new();
        record.write(&mut original).unwrap();
        let decoded = GroupSnapshot::read(&mut Cursor::new(original.as_slice())).unwrap();
        let mut rewritten = Vec::new();
        decoded.write(&mut rewritten).unwrap();
        assert_eq!(rewritten, original);
        for end in 0..original.len() {
            assert!(GroupSnapshot::read(&mut Cursor::new(&original[..end])).is_err());
        }
        let mut invalid = original.clone();
        invalid[27] = 2;
        assert!(GroupSnapshot::read(&mut Cursor::new(invalid.as_slice())).is_err());
        let mut invalid = original;
        *invalid.last_mut().unwrap() = 2;
        assert!(GroupSnapshot::read(&mut Cursor::new(invalid.as_slice())).is_err());
    }

    #[test]
    fn compact_v2_v11_roundtrip_preserves_slot_words() {
        fn array(count: usize, word_base: u32, present: Option<(usize, Chunk)>) -> Vec<u8> {
            let mut out = vec![0, 0x11, 0];
            for slot in 0..count {
                let chunk = present
                    .as_ref()
                    .filter(|(at, _)| *at == slot)
                    .map(|(_, chunk)| chunk);
                out.push(u8::from(chunk.is_some()));
                out.extend((word_base + slot as u32).to_le_bytes());
                if let Some(chunk) = chunk {
                    chunk.write(&mut out).unwrap();
                }
            }
            out
        }
        let mut record = vec![0, 2, 0];
        record.extend([0x39; 24]);
        record.extend(array(
            8,
            0x1100_0000,
            Some((
                2,
                Chunk {
                    id: 0x25,
                    data: b"fx".to_vec(),
                },
            )),
        ));
        let mut source = vec![0x42; 32];
        source[..3].copy_from_slice(&[0, 2, 1]);
        source[3..7].copy_from_slice(&3u32.to_le_bytes());
        for at in [11, 16, 29] {
            source[at] = 0;
        }
        record.extend(&source);
        record.extend(array(
            16,
            0x2200_0000,
            Some((
                5,
                Chunk {
                    id: 0x0d,
                    data: b"mod".to_vec(),
                },
            )),
        ));
        record.extend(array(
            32,
            0x3300_0000,
            Some((
                31,
                Chunk {
                    id: 0x0c,
                    data: b"ext".to_vec(),
                },
            )),
        ));
        record.push(1);

        let decoded = GroupSnapshot::read(&mut Cursor::new(record.as_slice())).unwrap();
        assert_eq!(decoded.fx.slot_words[0], 0x1100_0000);
        assert_eq!(decoded.fx.slot_words[2], 0x1100_0002);
        assert_eq!(decoded.internal.slot_words[5], 0x2200_0005);
        assert_eq!(decoded.external.slot_words[31], 0x3300_001f);
        let mut written = Vec::new();
        decoded.write(&mut written).unwrap();
        assert_eq!(written, record);
        let again = GroupSnapshot::read(&mut Cursor::new(written.as_slice())).unwrap();
        assert_eq!(again.fx.slot_words, decoded.fx.slot_words);
        assert_eq!(again.internal.items[5].as_ref().unwrap().data, b"mod");

        // Native modulator chunks keep presence-only v11 framing.
        let chunks = decoded.modulator_chunks().unwrap();
        for (chunk, count) in [(&chunks[0], 16u32), (&chunks[1], 32)] {
            let mut reader = Cursor::new(chunk.data.as_slice());
            let native = BParamArrayBParFX8::read(&mut reader, count).unwrap();
            assert_eq!(native.version, 0x11);
            assert!(native.slot_words.is_empty());
            assert_eq!(reader.position(), chunk.data.len() as u64);
        }

        let mut missing = decoded;
        missing.fx.slot_words.clear();
        assert!(missing.write(Vec::new()).is_err());
    }
}
