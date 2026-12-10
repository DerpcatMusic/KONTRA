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
}

impl BParamArrayBParFX8 {
    // ponytail: inline arrays lack serializer context; v11 slot-word framing needs a bounded chunk.
    pub fn read<R: ReadBytesExt>(mut reader: R, num_items: u32) -> Result<Self, Error> {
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
        for _ in 0..num_items {
            let flag = reader.read_u8()?;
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
        Ok(Self { version, items })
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
}
