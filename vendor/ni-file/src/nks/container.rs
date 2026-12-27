use std::io::{Cursor, Read, SeekFrom};

use flate2::read::{DeflateDecoder, ZlibDecoder};

use crate::{
    kontakt::{
        objects::{BPatchHeader, BPatchHeaderV42, BPatchMetaInfoHeader},
        schemas::{KontaktPreset, KontaktV1, KontaktV2},
        KontaktPatch,
    },
    read_bytes::ReadBytesExt,
    Error,
};

use super::error::NKSError;

#[derive(Debug)]
pub struct NKSContainer {
    pub header: BPatchHeader,
    pub compressed_data: Vec<u8>,
    pub meta_info: Option<BPatchMetaInfoHeader>,
    /// Trailing monolith archive or footer bytes following `compressed_data`.
    pub trailing_data: Vec<u8>,
    /// Absolute byte offset within the container stream where `trailing_data` starts.
    pub trailing_offset: u64,
}

/// Full parsed NKS container retaining wire endianness and any trailing monolith bytes.
#[derive(Debug)]
pub struct NKSReadResult {
    pub container: NKSContainer,
    pub big_endian: bool,
    pub trailing_data: Vec<u8>,
    /// Absolute byte offset within the container stream where `trailing_data` starts.
    pub trailing_offset: u64,
}

fn monolith_archive_in(
    trailing_data: &[u8],
    trailing_offset: u64,
) -> Option<(u64, crate::nkr::Archive)> {
    if trailing_data.len() < 22 {
        return None;
    }
    let start = if matches!(
        u32::from_le_bytes(trailing_data[..4].try_into().ok()?),
        0x5e70ac54 | 0x4916e63c | 0x3ce61649
    ) {
        0
    } else {
        trailing_data
            .windows(4)
            .position(|w| w == 0x5e70ac54u32.to_le_bytes())?
    };
    let archive = crate::nkr::Archive::read(Cursor::new(&trailing_data[start..])).ok()?;
    let abs_offset = trailing_offset.checked_add(start as u64)?;
    Some((abs_offset, archive))
}

impl NKSReadResult {
    /// Whether the header marks this container as a monolith with embedded samples.
    pub fn is_monolith(&self) -> bool {
        self.container.is_monolith()
    }

    /// If trailing monolith bytes contain an NKX/NKR directory (`0x5e70ac54`) or
    /// `NKSArchive` (`0x4916e63c`), index and return it.
    pub fn monolith_archive(&self) -> Option<crate::nkr::Archive> {
        self.monolith_archive_with_offset()
            .map(|(_, archive)| archive)
    }

    /// Like [`Self::monolith_archive`], also returning the archive's absolute
    /// byte offset inside the NKS file so callers can stream samples directly
    /// from disk without keeping `trailing_data` in RAM.
    pub fn monolith_archive_with_offset(&self) -> Option<(u64, crate::nkr::Archive)> {
        monolith_archive_in(&self.trailing_data, self.trailing_offset)
    }

    /// Moves `trailing_data` and `trailing_offset` onto `self.container` without cloning.
    pub fn into_container(mut self) -> NKSContainer {
        self.container.trailing_data = self.trailing_data;
        self.container.trailing_offset = self.trailing_offset;
        self.container
    }
}

impl NKSContainer {
    /// Whether the header marks this container as a monolith with embedded samples.
    pub fn is_monolith(&self) -> bool {
        match &self.header {
            BPatchHeader::BPatchHeaderV1(_) => false,
            BPatchHeader::BPatchHeaderV2(h) => h.is_monolith,
            BPatchHeader::BPatchHeaderV42(h) => h.is_monolith,
        }
    }

    /// If trailing monolith bytes contain an NKX/NKR directory (`0x5e70ac54`) or
    /// `NKSArchive` (`0x4916e63c`), return `(absolute_archive_offset, archive)`.
    pub fn monolith_archive_with_offset(&self) -> Option<(u64, crate::nkr::Archive)> {
        monolith_archive_in(&self.trailing_data, self.trailing_offset)
    }

    pub fn read<R: ReadBytesExt>(reader: R) -> Result<Self, NKSError> {
        Self::read_full(reader).map(NKSReadResult::into_container)
    }

    /// Read an NKS container (LE or BE Mac, standalone or legacy monolith) and also
    /// return its detected endianness and any trailing monolith/footer bytes.
    pub fn read_full<R: ReadBytesExt>(mut reader: R) -> Result<NKSReadResult, NKSError> {
        let magic = reader.read_u32_le()?;

        let big_endian = match magic {
            // Little-Endian NKS magics (x86 Windows / Intel Mac)
            0xB36EE55E | 0x7FA89012 | 0xA4D6E55A | 0x10874353 | 0xAB85EF01 | 0x74B5A69B => false,
            // Big-Endian NKS magics (PowerPC Mac)
            0x5EE56EB3 | 0x1290A87F | 0x5AE5D6A4 | 0x53438710 | 0x01EF85AB | 0x9BA6B574 => true,
            _ => return Err(NKSError::InvalidMagicNumber(magic)),
        };

        // For BPatchHeaderV1, this field is zlib_start
        let compressed_length = if big_endian {
            reader.read_u32_be()? as usize
        } else {
            reader.read_u32_le()? as usize
        };
        let header = BPatchHeader::read_with_endian(&mut reader, big_endian)?;
        let version = match &header {
            BPatchHeader::BPatchHeaderV1(_) => "v1",
            BPatchHeader::BPatchHeaderV2(_) => "v2",
            BPatchHeader::BPatchHeaderV42(_) => "v42",
        };
        let at = reader.stream_position()?;
        let size_field = if version == "v1" {
            "zlib offset"
        } else {
            "declared length"
        };

        let compressed_data = (|| -> Result<Vec<u8>, NKSError> {
            Ok(match header {
                BPatchHeader::BPatchHeaderV1(_) => {
                    // V1 stores the compressed stream's absolute start, not size.
                    if compressed_length < at as usize {
                        return Err(NKSError::Decompression("Invalid V1 zlib offset".into()));
                    }
                    reader.seek(SeekFrom::Start(compressed_length as u64))?;
                    reader.read_all()?
                }
                BPatchHeader::BPatchHeaderV2(_) => {
                    if compressed_length == 0 {
                        let mut buf = Vec::new();
                        reader.read_to_end(&mut buf)?;
                        buf
                    } else {
                        reader.read_bytes(compressed_length)?
                    }
                }
                BPatchHeader::BPatchHeaderV42(_) => reader.read_bytes(compressed_length)?,
            })
        })()
        .map_err(|e| {
            NKSError::context(
                format!("NKS {version} compressed body at offset {at}, {size_field} {compressed_length}"),
                e,
            )
        })?;

        let trailing_offset = reader.stream_position()?;
        let trailing_data = reader.read_all()?;
        // Treat the v4.2 metadata footer as best-effort optional: legacy monoliths
        // and stripped/older v4.2 patches may omit or replace the metadata footer.
        let meta_info = match header {
            BPatchHeader::BPatchHeaderV1(_) | BPatchHeader::BPatchHeaderV2(_) => None,
            BPatchHeader::BPatchHeaderV42(_) if trailing_data.is_empty() => None,
            BPatchHeader::BPatchHeaderV42(_) => {
                BPatchMetaInfoHeader::read_with_endian(&mut Cursor::new(&trailing_data), big_endian)
                    .ok()
            }
        };

        Ok(NKSReadResult {
            container: Self {
                header,
                compressed_data,
                meta_info,
                trailing_data: Vec::new(),
                trailing_offset,
            },
            big_endian,
            trailing_data,
            trailing_offset,
        })
    }

    /// Decompress raw internal preset data
    pub fn decompressed_preset(&self) -> Result<Vec<u8>, Error> {
        self.decompressed_preset_bounded(128 << 20)
    }

    /// Decode on a worker with an explicit expansion budget, including XML.
    pub fn decompressed_preset_bounded(&self, limit: usize) -> Result<Vec<u8>, Error> {
        if self.compressed_data.is_empty() {
            return Err(Error::Static("No compressed preset data"));
        }

        Ok(match &self.header {
            BPatchHeader::BPatchHeaderV1(_) | BPatchHeader::BPatchHeaderV2(_) => {
                // Plaintext uncompressed XML fallback (seen in some early Kontakt 1 patches).
                let trimmed = self
                    .compressed_data
                    .iter()
                    .copied()
                    .skip_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                    .next();
                if trimmed == Some(b'<') {
                    if self.compressed_data.len() > limit {
                        return Err(Error::Static("Expanded NKS preset exceeds decode limit"));
                    }
                    return Ok(self.compressed_data.clone());
                }

                // Standard zlib framing first; fall back to raw deflate (no zlib header).
                let zlib_attempt = || -> Result<Vec<u8>, Error> {
                    let decoder = ZlibDecoder::new(Cursor::new(&self.compressed_data));
                    let mut out = Vec::new();
                    decoder
                        .take((limit as u64).saturating_add(1))
                        .read_to_end(&mut out)?;
                    if out.len() > limit {
                        return Err(Error::Static("Expanded NKS preset exceeds decode limit"));
                    }
                    Ok(out)
                };

                match zlib_attempt() {
                    Ok(data) => data,
                    Err(zlib_err) => {
                        let decoder = DeflateDecoder::new(Cursor::new(&self.compressed_data));
                        let mut out = Vec::new();
                        if decoder
                            .take((limit as u64).saturating_add(1))
                            .read_to_end(&mut out)
                            .is_ok()
                            && !out.is_empty()
                        {
                            if out.len() > limit {
                                return Err(Error::Static(
                                    "Expanded NKS preset exceeds decode limit",
                                ));
                            }
                            out
                        } else {
                            return Err(zlib_err);
                        }
                    }
                }
            }
            BPatchHeader::BPatchHeaderV42(ref h) => {
                // fastlz decompression
                // let decompressed_data = lz77::decompress(reader).expect("lz77");

                let decompressed_size = h.decompressed_length as usize;
                // The FastLZ binding passes both lengths to its C API as signed ints.
                if decompressed_size > limit {
                    return Err(Error::Static("Expanded NKS preset exceeds decode limit"));
                }
                if decompressed_size == 0
                    || i32::try_from(decompressed_size).is_err()
                    || i32::try_from(self.compressed_data.len()).is_err()
                {
                    return Err(Error::Static("Invalid expanded NKS preset size"));
                }
                let mut decompressed_data = Vec::new();
                decompressed_data
                    .try_reserve_exact(decompressed_size)
                    .map_err(|_| Error::Static("Unable to allocate expanded NKS preset"))?;
                decompressed_data.resize(decompressed_size, 0);
                let result = fastlz::decompress(&self.compressed_data, &mut decompressed_data)
                    .map_err(|_| Error::Static("Invalid compressed NKS preset"))?;
                if result.len() != decompressed_size {
                    return Err(Error::Static("NKS decompression length mismatch"));
                }
                decompressed_data
            }
        })
    }

    /// Decompress internal preset data and return a KontaktPreset
    pub fn preset(&self) -> Result<KontaktPreset, Error> {
        let data = self.decompressed_preset()?;

        Ok(match &self.header {
            BPatchHeader::BPatchHeaderV1(_) => {
                let mut raw_preset = Cursor::new(data);

                KontaktPreset::KontaktV1(KontaktV1::read(&mut raw_preset)?)
            }
            BPatchHeader::BPatchHeaderV2(_) => {
                let raw_preset = Cursor::new(data);

                KontaktPreset::KontaktV2(KontaktV2::read(raw_preset)?)
            }
            BPatchHeader::BPatchHeaderV42(header) => {
                // fastlz compression
                let header: BPatchHeaderV42 = header.clone(); // an ugly clone

                KontaktPatch { header, data }.preset()?
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_nksv1_nki_0x5ee56eb3() -> Result<(), NKSError> {
        let file = File::open("tests/data/Containers/NKS/KontaktV1/000-kontaktv1-nki.nki")?;
        let nks = NKSContainer::read(file)?;

        assert!(matches!(nks.header, BPatchHeader::BPatchHeaderV1(_)));
        Ok(())
    }

    #[test]
    #[ignore]
    fn test_nksfile_read_phv2_monolith_kon2_nki() -> Result<(), NKSError> {
        let file =
            File::open("tests/data/Containers/NKS/KontaktV2/000-phv2_monolith_kon2_nki.nki")?;
        let _nks = NKSContainer::read(file)?;
        Ok(())
    }

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_nksfile_read_v42() -> Result<(), NKSError> {
        let file = File::open("tests/data/Containers/NKS/KontaktV42/4.2.4.5316-000.nki")?;
        let nks = NKSContainer::read(file)?;

        dbg!(nks.meta_info);
        // let _preset = nks.preset().unwrap();
        Ok(())
    }

    fn zlib_compress(data: &[u8]) -> Vec<u8> {
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    fn deflate_compress(data: &[u8]) -> Vec<u8> {
        use flate2::{write::DeflateEncoder, Compression};
        use std::io::Write;
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    fn fastlz_compress_bytes(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; data.len() + data.len() / 16 + 128];
        let slice = fastlz::compress(data, &mut out).unwrap();
        slice.to_vec()
    }

    fn build_v2_nks(big_endian: bool, is_monolith: bool, body: &[u8], tail: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        let magic: u32 = if big_endian { 0x1290A87F } else { 0x7FA89012 };
        buf.extend_from_slice(&magic.to_le_bytes());
        let u32_bytes = |v: u32| {
            if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let u16_bytes = |v: u16| {
            if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };

        buf.extend_from_slice(&u32_bytes(body.len() as u32));
        buf.extend_from_slice(&u16_bytes(260)); // header_version in 256..=271 -> V2

        // 160-byte BPatchHeaderV2 body
        let mut hdr = Vec::new();
        hdr.extend_from_slice(&u32_bytes(0x3E012A72)); // header_magic
        hdr.extend_from_slice(&u16_bytes(1)); // PatchType::NKI
        if big_endian {
            hdr.extend_from_slice(&[3, 5, 0, 2]); // 3.5.0.2
            hdr.extend_from_slice(b"Kon3");
        } else {
            hdr.extend_from_slice(&[2, 0, 5, 3]); // 3.5.0.2
            hdr.extend_from_slice(b"3noK");
        }
        hdr.extend_from_slice(&u32_bytes(1_200_000_000)); // created_at
        hdr.extend_from_slice(&u32_bytes(0)); // u_a
        hdr.extend_from_slice(&u16_bytes(12)); // zones
        hdr.extend_from_slice(&u16_bytes(2)); // groups
        hdr.extend_from_slice(&u16_bytes(1)); // instruments
        hdr.extend_from_slice(&u32_bytes(4096)); // pcm_data_len
        hdr.extend_from_slice(&u32_bytes(u32::from(is_monolith)));
        if big_endian {
            hdr.extend_from_slice(&[2, 0, 0, 0]);
        } else {
            hdr.extend_from_slice(&[0, 0, 0, 2]);
        }
        hdr.extend_from_slice(&u32_bytes(0)); // u_c
        hdr.extend_from_slice(&u32_bytes(0)); // cat_icon_idx
        hdr.extend_from_slice(b"Derpcat\0"); // 8-byte author
        hdr.extend_from_slice(&[0, 0, 0]); // cat1..3
        hdr.extend_from_slice(&[0u8; 85]); // url
        hdr.extend_from_slice(&u32_bytes(0)); // u_b
        hdr.extend_from_slice(&u32_bytes(0)); // patch_level
        hdr.extend_from_slice(&u32_bytes(42)); // svn_revision
        hdr.extend_from_slice(&u32_bytes(0)); // unknown_offset (4 trailing header bytes)
        assert_eq!(hdr.len(), 160);

        buf.extend_from_slice(&hdr);
        buf.extend_from_slice(body);
        buf.extend_from_slice(tail);
        buf
    }

    fn build_v42_nks(
        big_endian: bool,
        is_monolith: bool,
        decompressed: &[u8],
        tail: &[u8],
    ) -> Vec<u8> {
        let body = fastlz_compress_bytes(decompressed);
        let mut buf = Vec::new();
        let magic: u32 = if big_endian { 0x1290A87F } else { 0x7FA89012 };
        buf.extend_from_slice(&magic.to_le_bytes());
        let u32_bytes = |v: u32| {
            if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let u16_bytes = |v: u16| {
            if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };

        buf.extend_from_slice(&u32_bytes(body.len() as u32));
        buf.extend_from_slice(&u16_bytes(272)); // > 271 -> V42

        // 212-byte BPatchHeaderV42 body
        let mut hdr = Vec::new();
        hdr.extend_from_slice(&u32_bytes(0xEA37631A));
        hdr.extend_from_slice(&u16_bytes(1)); // NKI
        if big_endian {
            hdr.extend_from_slice(&[4, 2, 4, 0]);
            hdr.extend_from_slice(b"Kon4");
        } else {
            hdr.extend_from_slice(&[0, 4, 2, 4]);
            hdr.extend_from_slice(b"4noK");
        }
        hdr.extend_from_slice(&u32_bytes(1_300_000_000));
        hdr.extend_from_slice(&u32_bytes(0)); // u_a
        hdr.extend_from_slice(&u16_bytes(4)); // zones
        hdr.extend_from_slice(&u16_bytes(1)); // groups
        hdr.extend_from_slice(&u16_bytes(1)); // instruments
        hdr.extend_from_slice(&u32_bytes(0)); // pcm_data_len
        hdr.extend_from_slice(&u32_bytes(u32::from(is_monolith)));
        if big_endian {
            hdr.extend_from_slice(&[4, 2, 0, 0]);
        } else {
            hdr.extend_from_slice(&[0, 0, 2, 4]);
        }
        hdr.extend_from_slice(&u32_bytes(0)); // u_c
        hdr.extend_from_slice(&u32_bytes(0)); // cat_icon_idx
        hdr.extend_from_slice(b"NI Test\0"); // 8-byte author
        hdr.extend_from_slice(&[0, 0, 0]);
        hdr.extend_from_slice(&[0u8; 85]); // url
        hdr.extend_from_slice(&u32_bytes(0)); // u_b
        hdr.extend_from_slice(&u32_bytes(0)); // flags
        hdr.extend_from_slice(&[0u8; 16]); // md5
        hdr.extend_from_slice(&u32_bytes(5316)); // svn
        hdr.extend_from_slice(&u32_bytes(0)); // crc32_fast
        hdr.extend_from_slice(&u32_bytes(decompressed.len() as u32));
        hdr.extend_from_slice(&[0u8; 32]); // padding
        assert_eq!(hdr.len(), 212);

        buf.extend_from_slice(&hdr);
        buf.extend_from_slice(&body);
        buf.extend_from_slice(tail);
        buf
    }

    #[test]
    fn big_endian_mac_nks_v1_v2_and_v42_decode_cleanly() {
        // Big-Endian NKS v1 (0x5EE56EB3) with raw deflate XML.
        let xml = b"<Program name=\"MacLead\"><Groups><Group name=\"G1\"/></Groups></Program>";
        let raw_deflate = deflate_compress(xml);
        let mut v1 = Vec::new();
        v1.extend_from_slice(&0x5EE56EB3u32.to_le_bytes()); // BE magic on disk
        v1.extend_from_slice(&36u32.to_be_bytes()); // zlib_start = 36
        v1.extend_from_slice(&80u16.to_be_bytes()); // header_version < 256 -> V1
        v1.extend_from_slice(&2u16.to_be_bytes()); // u_version
        v1.extend_from_slice(&0u32.to_be_bytes());
        v1.extend_from_slice(&0u32.to_be_bytes());
        v1.extend_from_slice(&1u32.to_be_bytes());
        v1.extend_from_slice(&1_100_000_000u32.to_be_bytes()); // timestamp
        v1.extend_from_slice(&512u32.to_be_bytes()); // samples_size
        v1.extend_from_slice(&0u32.to_be_bytes());
        assert_eq!(v1.len(), 36);
        v1.extend_from_slice(&raw_deflate);

        let parsed_v1 = NKSContainer::read_full(Cursor::new(&v1)).unwrap();
        assert!(parsed_v1.big_endian);
        assert!(matches!(
            parsed_v1.container.header,
            BPatchHeader::BPatchHeaderV1(_)
        ));
        assert_eq!(parsed_v1.container.decompressed_preset().unwrap(), xml);

        // Big-Endian NKS v2 (0x1290A87F) with zlib XML.
        let k2_xml = b"<K2_Program name=\"PowerPC Piano\"></K2_Program>";
        let v2_bytes = build_v2_nks(true, false, &zlib_compress(k2_xml), &[]);
        let parsed_v2 = NKSContainer::read_full(Cursor::new(&v2_bytes)).unwrap();
        assert!(parsed_v2.big_endian);
        match &parsed_v2.container.header {
            BPatchHeader::BPatchHeaderV2(h) => {
                assert_eq!(h.app_signature, "Kon3");
                assert_eq!(h.patch_version.to_string(), "3.5.0.2");
                assert_eq!(h.number_of_zones, 12);
            }
            other => panic!("expected V2 header, got {other:?}"),
        }
        assert_eq!(parsed_v2.container.decompressed_preset().unwrap(), k2_xml);

        // Big-Endian NKS v4.2 without optional BPatchMetaInfoHeader footer.
        let payload = vec![0x42u8; 256];
        let v42_bytes = build_v42_nks(true, false, &payload, &[]);
        let parsed_v42 = NKSContainer::read_full(Cursor::new(&v42_bytes)).unwrap();
        assert!(parsed_v42.big_endian);
        assert!(parsed_v42.container.meta_info.is_none());
        match &parsed_v42.container.header {
            BPatchHeader::BPatchHeaderV42(h) => {
                assert_eq!(h.app_signature, "Kon4");
                assert_eq!(h.patch_version.to_string(), "4.2.4.0");
            }
            other => panic!("expected V42 header, got {other:?}"),
        }
        assert_eq!(parsed_v42.container.decompressed_preset().unwrap(), payload);
    }

    #[test]
    fn legacy_nks_v2_and_v42_monoliths_preserve_preset_and_trailing_data() {
        let k2_xml = b"<K2_Program name=\"MonoPatch\"></K2_Program>";
        let sample_tail = b"MONOLITH_SAMPLE_TAIL_BYTES";
        let v2_mono = build_v2_nks(false, true, &zlib_compress(k2_xml), sample_tail);
        let parsed_v2 = NKSContainer::read_full(Cursor::new(&v2_mono)).unwrap();
        assert!(parsed_v2.is_monolith());
        assert_eq!(parsed_v2.container.decompressed_preset().unwrap(), k2_xml);
        assert_eq!(parsed_v2.trailing_data, sample_tail);

        let payload = vec![0x11u8; 256];
        let v42_mono = build_v42_nks(false, true, &payload, sample_tail);
        let parsed_v42 = NKSContainer::read_full(Cursor::new(&v42_mono)).unwrap();
        assert!(parsed_v42.is_monolith());
        assert!(parsed_v42.container.meta_info.is_none());
        assert_eq!(parsed_v42.container.decompressed_preset().unwrap(), payload);
        assert_eq!(parsed_v42.trailing_data, sample_tail);
    }
}
