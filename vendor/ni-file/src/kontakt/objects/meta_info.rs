use crate::{nks::error::NKSError, read_bytes::ReadBytesExt};

/// The header of the metadata (footer) of a Kontakt42 preset.
///
/// | Offset | Length | Type     | Meaning                     | Default    | Notes                                    |
/// |--------|--------|----------|-----------------------------|------------|------------------------------------------|
/// | 0x00   | 0x04   | uint32_t | metaMagic                   | 0xAEE10EB0 | BE: 0xb00ee1ae                               |
#[derive(Debug)]
pub struct BPatchMetaInfoHeader {
    /// An XML SoundInfoItem document.
    soundinfo: String,
}

impl BPatchMetaInfoHeader {
    pub fn read<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, false)
    }

    pub fn read_be<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, true)
    }

    pub fn read_with_endian<R: ReadBytesExt>(
        mut reader: R,
        big_endian: bool,
    ) -> Result<Self, NKSError> {
        let magic: u32 = if big_endian {
            reader.read_u32_be()?
        } else {
            reader.read_u32_le()?
        };
        if magic != 0xB00EE1AE && magic != 0xAEE10EB0 {
            return Err(NKSError::InvalidMetadataMagic(magic));
        }

        // Found: 1
        let _u_a = reader.read_u8()?;

        // always 1
        let _u_b = reader.read_u8()?;

        // chunk id
        let _u_c = if big_endian {
            reader.read_u16_be()?
        } else {
            reader.read_u16_le()?
        };

        let soundinfo = String::new();

        Ok(Self { soundinfo })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_kontakt_1() -> Result<(), NKSError> {
        BPatchMetaInfoHeader::read(File::open(
            "tests/data/Objects/BPatchMetaInfoHeader/BPatchMetaInfoHeader-000",
        )?)?;
        Ok(())
    }
}
