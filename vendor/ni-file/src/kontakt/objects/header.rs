///
/// magic = 0xa4d6e55a || 0xab85ef01 || 0xb36ee55e || 0x10874353 ||  0x74b5a69b || 0x7fa89012
///
/// headerVersion
///     < 256           36 bytes
///     > 256 && < 271  170 bytes
///     > 271           222 bytes
///
use std::io::Cursor;

use time::OffsetDateTime;

use crate::{nks::error::NKSError, read_bytes::ReadBytesExt};

#[derive(Debug, PartialEq)]
pub enum BPatchHeader {
    BPatchHeaderV1(BPatchHeaderV1),
    BPatchHeaderV2(BPatchHeaderV2),
    BPatchHeaderV42(BPatchHeaderV42),
}

impl BPatchHeader {
    pub fn read_le<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, false)
    }

    pub fn read_be<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, true)
    }

    pub fn read_with_endian<R: ReadBytesExt>(
        mut reader: R,
        big_endian: bool,
    ) -> Result<Self, NKSError> {
        let at = reader.stream_position()?;
        let header_version = if big_endian {
            reader.read_u16_be()?
        } else {
            reader.read_u16_le()?
        };
        match header_version {
            0..=255 => {
                BPatchHeaderV1::read_with_endian(&mut reader, big_endian).map(Self::BPatchHeaderV1)
            }
            256..=271 => {
                BPatchHeaderV2::read_with_endian(&mut reader, big_endian).map(Self::BPatchHeaderV2)
            }
            _ => BPatchHeaderV42::read_with_endian(&mut reader, big_endian)
                .map(Self::BPatchHeaderV42),
        }
        .map_err(|e| {
            NKSError::context(
                format!("NKS patch header at offset {at}, format word 0x{header_version:04x}"),
                e,
            )
        })
    }
}

fn read_u16_e<R: ReadBytesExt>(r: &mut R, be: bool) -> Result<u16, NKSError> {
    Ok(if be {
        r.read_u16_be()?
    } else {
        r.read_u16_le()?
    })
}

fn read_u32_e<R: ReadBytesExt>(r: &mut R, be: bool) -> Result<u32, NKSError> {
    Ok(if be {
        r.read_u32_be()?
    } else {
        r.read_u32_le()?
    })
}

fn read_version_e<R: ReadBytesExt>(r: &mut R, be: bool) -> Result<NKIAppVersion, NKSError> {
    let b = [r.read_u8()?, r.read_u8()?, r.read_u8()?, r.read_u8()?];
    Ok(if be {
        NKIAppVersion {
            major: b[0],
            minor_1: b[1],
            minor_2: b[2],
            minor_3: b[3],
        }
    } else {
        NKIAppVersion {
            minor_3: b[0],
            minor_2: b[1],
            minor_1: b[2],
            major: b[3],
        }
    })
}

fn read_fourcc_e<R: ReadBytesExt>(r: &mut R, be: bool) -> Result<String, NKSError> {
    let mut bytes = r.read_bytes(4)?;
    if !be {
        bytes.reverse();
    }
    Ok(bytes.into_iter().map(|c| c as char).collect())
}

fn decode_header_text(bytes: Vec<u8>) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = &bytes[..end];
    match std::str::from_utf8(slice) {
        Ok(s) => s.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(slice).0.into_owned(),
    }
}

/// The header of a Kontakt42 NKS File.
#[derive(Debug, PartialEq, Clone)]
pub struct BPatchHeaderV42 {
    pub patch_type: PatchType,
    /// Patch version (often higher than the Kontakt version that created it)
    pub patch_version: NKIAppVersion,
    pub app_signature: String,
    pub created_at: time::Date,
    /// Only used in V2
    pub u_a: u32,
    pub number_of_zones: u16,
    pub number_of_groups: u16,
    pub number_of_instruments: u16,
    /// Total length of all PCM sample data in bytes (not including RIFF header data)
    /// Should be: numBytesSamplesTotal
    pub pcm_data_len: u32,
    pub is_monolith: bool,
    pub min_supported_version: NKIAppVersion,
    pub u_c: u32,
    pub cat_icon_idx: u32,
    pub instrument_author: String,
    pub instrument_cat1: u8,
    pub instrument_cat2: u8,
    pub instrument_cat3: u8,
    pub instrument_url: String,
    pub u_b: u32,
    /// Unknown bit flags. Known values: 0, 32, 36, 37, 44
    pub flags: u32,
    /// MD5 checksum of the decompressed chunk data
    pub md5_checksum: Vec<u8>,
    /// The final part (patch level) of the authoring app version number.
    /// For example, for Kontakt 5.0.2.5641, the svn revision is 5641.
    pub svn_revision: u32,
    /// CRC32 checksum of the compressed binary data
    pub crc32_fast: [u8; 4],
    /// Length in bytes of the decompressed inner preset chunk (unused in NISound documents)
    pub decompressed_length: u32,
}

/// The header of a Kontakt2 NKS File.
#[derive(Debug, PartialEq)]
pub struct BPatchHeaderV2 {
    pub patch_type: PatchType,
    /// Patch version (often higher than the Kontakt version that created it)
    pub patch_version: NKIAppVersion,
    pub app_signature: String,
    pub created_at: time::Date,
    /// Only used in V2. Seems to be related to filesize.
    pub u_a: u32,
    pub number_of_zones: u16,
    pub number_of_groups: u16,
    pub number_of_instruments: u16,
    /// Total length of all PCM sample data in bytes (not including RIFF header data)
    /// Should be: numBytesSamplesTotal
    pub pcm_data_len: u32,
    pub is_monolith: bool,
    pub min_supported_version: NKIAppVersion,
    pub u_c: u32,
    pub cat_icon_idx: u32,
    pub instrument_author: String,
    pub instrument_url: String,
    pub instrument_cat1: u8,
    pub instrument_cat2: u8,
    pub instrument_cat3: u8,
    pub svn_revision: u32,
    pub patch_level: u32,
    pub u_b: u32,
    pub unknown_offset: u32,
}

/// The header of a Kontakt1 NKS File.
#[derive(Debug, PartialEq)]
pub struct BPatchHeaderV1 {
    pub u_version: u16,
    pub u_a: u32,
    pub u_b: u32,
    pub u_c: u32,
    pub u_d: u32,
    pub created_at: time::Date,
    pub samples_size: u32,
}

impl BPatchHeaderV1 {
    pub fn read_le<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, false)
    }

    pub fn read_be<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, true)
    }

    pub fn read_with_endian<R: ReadBytesExt>(
        mut reader: R,
        big_endian: bool,
    ) -> Result<Self, NKSError> {
        let u_version = read_u16_e(&mut reader, big_endian)?; // version? usually 2
        let u_a = read_u32_e(&mut reader, big_endian)?; // ?
        let u_b = read_u32_e(&mut reader, big_endian)?; // ?
        let u_c = read_u32_e(&mut reader, big_endian)?; // ?

        let timestamp =
            OffsetDateTime::from_unix_timestamp(read_u32_e(&mut reader, big_endian)? as i64)
                .map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid timestamp")
                })?;
        let created_at: time::Date = timestamp.date();

        let samples_size = read_u32_e(&mut reader, big_endian)?; // total size of all samples

        let u_d = read_u32_e(&mut reader, big_endian)?; // mostly 0, found 1

        Ok(Self {
            u_version,
            u_a,
            u_b,
            u_c,
            u_d,
            created_at,
            samples_size,
        })
    }
}

impl BPatchHeaderV2 {
    pub fn read_le<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, false)
    }

    pub fn read_be<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, true)
    }

    pub fn read_with_endian<R: ReadBytesExt>(
        mut reader: R,
        big_endian: bool,
    ) -> Result<Self, NKSError> {
        let data = reader.read_bytes(160)?; // 170 - 10
        let mut reader = Cursor::new(data);

        let header_magic = read_u32_e(&mut reader, big_endian)?;
        if header_magic != u32::swap_bytes(0x722A013E) && header_magic != 0x722A013E {
            return Err(NKSError::InvalidMagicNumber(header_magic));
        }

        let patch_type: PatchType = read_u16_e(&mut reader, big_endian)?.into();
        let patch_version = read_version_e(&mut reader, big_endian)?;
        let app_signature = read_fourcc_e(&mut reader, big_endian)?;

        let datetime =
            OffsetDateTime::from_unix_timestamp(read_u32_e(&mut reader, big_endian)? as i64)
                .map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid timestamp")
                })?;
        let created_at: time::Date = datetime.date();

        let u_a = read_u32_e(&mut reader, big_endian)?;

        let number_of_zones = read_u16_e(&mut reader, big_endian)?;
        let number_of_groups = read_u16_e(&mut reader, big_endian)?;
        let number_of_instruments = read_u16_e(&mut reader, big_endian)?;

        let pcm_data_len = read_u32_e(&mut reader, big_endian)?;
        let is_monolith = read_u32_e(&mut reader, big_endian)? == 1;

        let min_supported_version = read_version_e(&mut reader, big_endian)?;

        let u_c = read_u32_e(&mut reader, big_endian)?;

        let cat_icon_idx = read_u32_e(&mut reader, big_endian)?;

        let instrument_author = decode_header_text(reader.read_bytes(8)?);

        let instrument_cat1 = reader.read_u8()?;
        let instrument_cat2 = reader.read_u8()?;
        let instrument_cat3 = reader.read_u8()?;

        let instrument_url = decode_header_text(reader.read_bytes(85)?);

        let u_b = read_u32_e(&mut reader, big_endian)?;
        let patch_level = read_u32_e(&mut reader, big_endian)?;
        let svn_revision = read_u32_e(&mut reader, big_endian)?;
        let unknown_offset = 0;

        Ok(Self {
            patch_type,
            patch_version,
            app_signature,
            created_at,
            u_a,
            u_c,
            pcm_data_len,
            number_of_zones,
            number_of_groups,
            number_of_instruments,
            is_monolith,
            min_supported_version,
            cat_icon_idx,
            instrument_author,
            instrument_url,
            instrument_cat1,
            instrument_cat2,
            instrument_cat3,
            svn_revision,
            u_b,
            patch_level,
            unknown_offset,
        })
    }
}

impl BPatchHeaderV42 {
    pub fn read_le<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, false)
    }

    pub fn read_be<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_with_endian(reader, true)
    }

    pub fn read_with_endian<R: ReadBytesExt>(
        mut reader: R,
        big_endian: bool,
    ) -> Result<Self, NKSError> {
        let data = reader.read_bytes(212)?; // 222 - 10
        let mut reader = Cursor::new(data);

        let magic = read_u32_e(&mut reader, big_endian)?;
        if magic != 0xEA37631A && magic != u32::swap_bytes(0xEA37631A) {
            return Err(NKSError::InvalidMagicNumber(magic));
        }

        let patch_type: PatchType = read_u16_e(&mut reader, big_endian)?.into();
        let patch_version = read_version_e(&mut reader, big_endian)?;
        let app_signature = read_fourcc_e(&mut reader, big_endian)?;

        let datetime =
            OffsetDateTime::from_unix_timestamp(read_u32_e(&mut reader, big_endian)? as i64)
                .map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid timestamp")
                })?;
        let created_at: time::Date = datetime.date();

        let u_a = read_u32_e(&mut reader, big_endian)?;

        let number_of_zones = read_u16_e(&mut reader, big_endian)?;
        let number_of_groups = read_u16_e(&mut reader, big_endian)?;
        let number_of_instruments = read_u16_e(&mut reader, big_endian)?;

        let pcm_data_len = read_u32_e(&mut reader, big_endian)?;
        let is_monolith = read_u32_e(&mut reader, big_endian)? == 1;

        let min_supported_version = read_version_e(&mut reader, big_endian)?;

        let u_c = read_u32_e(&mut reader, big_endian)?;

        let cat_icon_idx = read_u32_e(&mut reader, big_endian)?;

        let instrument_author = decode_header_text(reader.read_bytes(8)?);

        let instrument_cat1 = reader.read_u8()?;
        let instrument_cat2 = reader.read_u8()?;
        let instrument_cat3 = reader.read_u8()?;

        let instrument_url = decode_header_text(reader.read_bytes(85)?);

        let u_b = read_u32_e(&mut reader, big_endian)?;

        // NOTE: most likely some kind of bitflag field, as values
        // in the wild are 0x00 (0) or 0x01 (32)
        let flags = read_u32_e(&mut reader, big_endian)?;

        let md5_checksum = reader.read_bytes(16)?;
        let svn_revision = read_u32_e(&mut reader, big_endian)?;

        let crc32_fast = read_u32_e(&mut reader, big_endian)?.to_be_bytes();
        let decompressed_length = read_u32_e(&mut reader, big_endian)?;

        // seems all zero bytes
        let _padding = reader.read_bytes(32)?;

        Ok(Self {
            patch_type,
            patch_version,
            app_signature,
            created_at,
            u_a,
            number_of_zones,
            number_of_groups,
            number_of_instruments,
            pcm_data_len,
            is_monolith,
            min_supported_version,
            // Almost always 0, 1 in Rise and Hit Library
            u_c,
            cat_icon_idx,
            instrument_author,
            instrument_cat1,
            instrument_cat2,
            instrument_cat3,
            instrument_url,
            u_b,
            flags,
            md5_checksum,
            svn_revision,
            crc32_fast,
            decompressed_length,
        })
    }
}

#[derive(PartialEq, Clone)]
pub struct NKIAppVersion {
    pub major: u8,
    pub minor_1: u8,
    pub minor_2: u8,
    pub minor_3: u8,
}

impl std::fmt::Debug for NKIAppVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}.{}.{}.{}",
            self.major, self.minor_1, self.minor_2, self.minor_3
        )
    }
}

impl std::fmt::Display for NKIAppVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}.{}.{}.{}",
            self.major, self.minor_1, self.minor_2, self.minor_3,
        )
    }
}

#[derive(Debug, PartialEq, Clone)]
pub enum PatchType {
    NKM,
    NKI,
    NKB,
    NKP,
    NKG,
    NKZ,
    Unknown(u16),
}

impl PatchType {
    /// Get a label for a PatchType (FileTypeProxy), without implying layout support.
    pub fn description(&self) -> String {
        match self {
            PatchType::NKB => "Bank",
            PatchType::NKG => "Group",
            PatchType::NKI => "Instrument",
            PatchType::NKM => "Multi",
            PatchType::NKP => "Preset",
            PatchType::NKZ => "NKZ (layout unknown)",
            PatchType::Unknown(id) => return format!("Unknown patch type (0x{id:04x})"),
        }
        .into()
    }
}

impl From<u16> for PatchType {
    fn from(value: u16) -> Self {
        use PatchType::*;
        match value {
            0 => NKM,
            1 => NKI,
            2 => NKB,
            3 => NKP,
            4 => NKG,
            5 => NKZ,
            _ => Unknown(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    #[test]
    fn reader_regression_version_and_patch_descriptions() {
        let version = NKIAppVersion {
            major: 7,
            minor_1: 5,
            minor_2: 3,
            minor_3: 1,
        };
        assert_eq!(version.to_string(), "7.5.3.1");
        assert_eq!(version.to_string(), format!("{version:?}"));
        for (id, description) in [
            (0, "Multi"),
            (1, "Instrument"),
            (2, "Bank"),
            (3, "Preset"),
            (4, "Group"),
            (5, "NKZ (layout unknown)"),
            (0xabcd, "Unknown patch type (0xabcd)"),
        ] {
            assert_eq!(PatchType::from(id).description(), description);
        }
    }

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_header_v1_read() -> Result<(), NKSError> {
        let file = File::open("tests/data/Objects/Kontakt/BPatchHeaderV1/BPatchHeaderV1-000")?;
        println!("{:?}", BPatchHeader::read_le(file)?);
        Ok(())
    }

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_header_v2_read() -> Result<(), NKSError> {
        let file = File::open("tests/data/Objects/Kontakt/BPatchHeaderV2/BPatchHeaderV2-000")?;
        println!("{:?}", BPatchHeader::read_le(file)?);
        Ok(())
    }

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_header_v42_read() -> Result<(), NKSError> {
        let file = File::open("tests/data/Objects/Kontakt/BPatchHeaderV42/BPatchHeaderV42-000")?;
        println!("{:?}", BPatchHeader::read_le(file)?);
        Ok(())
    }
}
