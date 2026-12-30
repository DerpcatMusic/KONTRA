use std::io::Cursor;

use crate::{
    kontakt::{chunk::Chunk, KontaktError},
    read_bytes::ReadBytesExt,
    Error, NIFileError,
};

use super::BParFX;

/// Type:           StructuredObject
/// SerType:        0x3A
/// Versions:       0x10, 0x11, 0x12, 0x13
/// Kontakt 7:      BParameterArraySer<BParFX,8>
/// KontaktIO:      BParamArray<8>
#[doc = include_str!("../../../doc/presets/Kontakt/BParamArray.md")]
#[derive(Debug)]
pub struct BParamArrayBParFX8 {
    pub version: u16,
    pub items: Vec<Option<Chunk>>,
    /// Opaque per-slot words stored by v0x11 snapshot arrays; empty otherwise.
    pub slot_words: Vec<u32>,
}

impl BParamArrayBParFX8 {
    // Inline instrument arrays omit the v11 slot word; snapshot readers use
    // `read_snapshot` instead because their context carries the slot word.
    pub fn read<R: ReadBytesExt>(reader: R, num_items: u32) -> Result<Self, Error> {
        Self::read_with(reader, num_items, false)
    }

    /// Reads an array inside a snapshot: the snapshot reader's context makes
    /// version v11 store an opaque u32 slot word after each presence byte.
    pub fn read_snapshot<R: ReadBytesExt>(reader: R, num_items: u32) -> Result<Self, Error> {
        Self::read_with(reader, num_items, true)
    }

    fn read_with<R: ReadBytesExt>(
        mut reader: R,
        num_items: u32,
        snapshot: bool,
    ) -> Result<Self, Error> {
        let is_structured_data = reader.read_bool()?;
        let version = reader.read_u16_le()?;
        if is_structured_data || !matches!(version, 0x0..=0x15) {
            return Err(NIFileError::Generic(format!(
                "Unsupported BParamArrayBParFX8 v{version:x} (structured: {is_structured_data})"
            )));
        }
        // v0x13..=0x15 serialize the array length before the existing slot records.
        if version >= 0x13 && reader.read_u32_le()? != num_items {
            return Err(NIFileError::Generic(
                "BParamArray slot count differs from its array".into(),
            ));
        }
        let mut items = Vec::with_capacity(num_items as usize);
        let mut slot_words = Vec::new();
        for _ in 0..num_items {
            let flag = reader.read_u8()?;
            if snapshot && version == 0x11 {
                slot_words.push(reader.read_u32_le()?);
            }
            items.push(match flag {
                0 => None,
                1 => Some(Chunk::read(&mut reader)?),
                flag => {
                    return Err(NIFileError::Generic(format!(
                        "Invalid BParamArray slot flag {flag}"
                    )))
                }
            });
        }
        Ok(Self {
            version,
            items,
            slot_words,
        })
    }

    pub fn fx_items(&self) -> Result<Vec<BParFX>, Error> {
        Ok(self
            .items
            .iter()
            .filter_map(|c| c.as_ref())
            .filter_map(|c| BParFX::try_from(c).ok())
            .collect())
    }

    pub fn len(&self) -> usize {
        self.items.iter().filter(|p| p.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.items.iter().all(Option::is_none)
    }
}

impl std::convert::TryFrom<&Chunk> for BParamArrayBParFX8 {
    type Error = Error;

    fn try_from(chunk: &Chunk) -> Result<Self, Self::Error> {
        if chunk.id != 0x3A {
            return Err(KontaktError::IncorrectID {
                expected: 0x3A,
                got: chunk.id,
            }
            .into());
        }
        if chunk.data.get(..3) == Some(&[0, 0x11, 0]) {
            let object = super::super::StructuredObject::try_from(chunk)?;
            let occupied = super::modulation::read_param_slots(&object, 8)?;
            let mut items: Vec<_> = (0..8).map(|_| None).collect();
            for (slot, child) in occupied {
                items[slot] = Some(child);
            }
            return Ok(Self {
                version: object.version,
                items,
                slot_words: Vec::new(),
            });
        }
        let reader = Cursor::new(&chunk.data);
        Self::read(reader, 8)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use crate::Error;

    use super::*;

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_bparam_array_v10() -> Result<(), Error> {
        let file = File::open("tests/data/Objects/Kontakt/BParameterArray/BParameterArray-001")?;
        let arr = BParamArrayBParFX8::read(file, 8)?;

        assert_eq!(arr.items.len(), 8);
        Ok(())
    }

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_bparam_array_v12() -> Result<(), Error> {
        let file = File::open("tests/data/Objects/Kontakt/BParameterArray/BParameterArray-000")?;
        let arr = BParamArrayBParFX8::read(file, 8)?;

        assert_eq!(arr.items.len(), 8);
        Ok(())
    }

    #[test]
    fn snapshot_v11_reads_inline_slot_words() {
        let mut data = vec![0, 0x11, 0];
        for slot in 0..8u32 {
            let present = slot == 3;
            data.push(u8::from(present));
            data.extend((0xdead_0000 + slot).to_le_bytes());
            if present {
                Chunk {
                    id: 0x25,
                    data: b"authored".to_vec(),
                }
                .write(&mut data)
                .unwrap();
            }
        }
        let used = data.len();
        data.extend([0xa5; 4]);
        let mut reader = Cursor::new(data.as_slice());
        let arr = BParamArrayBParFX8::read_snapshot(&mut reader, 8).unwrap();
        assert_eq!(reader.position(), used as u64);
        assert_eq!(arr.len(), 1);
        assert!(arr.items[3].is_some());
        assert_eq!(
            arr.slot_words,
            (0..8u32).map(|slot| 0xdead_0000 + slot).collect::<Vec<_>>()
        );

        // All-empty v11 snapshot arrays still consume one u32 word per slot.
        let mut empty = vec![0, 0x11, 0];
        empty.resize(3 + 8 * 5, 0);
        let mut reader = Cursor::new(empty.as_slice());
        assert_eq!(
            BParamArrayBParFX8::read_snapshot(&mut reader, 8)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(reader.position(), empty.len() as u64);
    }
}
