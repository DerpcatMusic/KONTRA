use std::collections::HashMap;

use crate::{read_bytes::ReadBytesExt, Error};

use super::{
    chunk::Chunk,
    objects::{FNTableImpl, FileNameListPreK51, Program},
};

#[derive(Debug)]
pub struct KontaktChunks(pub Vec<Chunk>);

impl KontaktChunks {
    /// Write every raw chunk in original order, including repeated and unknown IDs.
    pub fn write<W: std::io::Write>(&self, mut writer: W) -> Result<(), Error> {
        for chunk in &self.0 {
            chunk.write(&mut writer)?;
        }
        Ok(())
    }

    pub fn read<R: ReadBytesExt>(mut reader: R) -> Result<Self, Error> {
        let mut objects = Vec::new();

        let position = reader.stream_position()?;
        let end = reader.seek(std::io::SeekFrom::End(0))?;
        reader.seek(std::io::SeekFrom::Start(position))?;
        while reader.stream_position()? < end {
            objects.push(Chunk::read(&mut reader)?);
        }

        Ok(Self(objects))
    }

    /// Reads all chunks from `reader`, preserving already-parsed chunks and
    /// returning a trailing-chunk notice instead of aborting when trailing
    /// corrupt/unknown chunks follow a valid `Program` (`0x28`), `Bank` (`0x03`),
    /// or `ProgramContainer` (`0x29`) chunk.
    pub fn read_with_issues<R: ReadBytesExt>(mut reader: R) -> Result<(Self, Vec<String>), Error> {
        let mut objects = Vec::new();
        let mut issues = Vec::new();

        let position = reader.stream_position()?;
        let end = reader.seek(std::io::SeekFrom::End(0))?;
        reader.seek(std::io::SeekFrom::Start(position))?;
        while reader.stream_position()? < end {
            let at = reader.stream_position()?;
            match Chunk::read(&mut reader) {
                Ok(chunk) => objects.push(chunk),
                Err(err) => {
                    let has_primary = objects.iter().any(|c| matches!(c.id, 0x28 | 0x03 | 0x29));
                    if has_primary {
                        let remaining = end.saturating_sub(at);
                        issues.push(format!(
                            "trailing chunk at offset {at} ({remaining} bytes remaining): {err}"
                        ));
                        break;
                    }
                    return Err(err);
                }
            }
        }

        Ok((Self(objects), issues))
    }

    pub fn first(&self) -> Option<&Chunk> {
        self.0.first()
    }

    pub fn last(&self) -> Option<&Chunk> {
        self.0.last()
    }

    pub fn find_first(&self, id: u16) -> Option<&Chunk> {
        self.0.iter().find(|c| c.id == id)
    }

    pub fn find(&self, id: u16) -> Vec<&Chunk> {
        self.0.iter().filter(|c| c.id == id).collect()
    }

    pub fn program(&self) -> Option<Result<Program, Error>> {
        self.find_first(0x28).map(Program::try_from)
    }

    pub fn filename_tables(&self) -> Result<Option<FNTableImpl>, Error> {
        if let Some(chunk) = self.find_first(0x4b) {
            return Ok(Some(FNTableImpl::try_from(chunk)?));
        }

        // TODO: convert FileNameListPreK51

        Ok(None)
    }

    pub fn filename_table(&self) -> Option<Result<HashMap<u32, String>, Error>> {
        if let Some(chunk) = self.find_first(0x4b) {
            return Some(FNTableImpl::try_from(chunk).map(|f| f.sample_filetable));
        }

        if let Some(chunk) = self.find_first(0x3d) {
            return Some(FileNameListPreK51::try_from(chunk).map(|f| f.sample_filetable));
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn trailing_corrupt_chunk_after_program_preserves_chunks_and_reports_issue() {
        let mut bytes = Vec::new();
        Chunk {
            id: 0x28,
            data: vec![1, 2, 3, 4],
        }
        .write(&mut bytes)
        .unwrap();
        // Append corrupt/truncated trailing chunk header + declared 100 bytes with only 2 present.
        bytes.extend_from_slice(&0x0099u16.to_le_bytes());
        bytes.extend_from_slice(&100u32.to_le_bytes());
        bytes.extend_from_slice(&[0xaa, 0xbb]);

        let (chunks, issues) = KontaktChunks::read_with_issues(Cursor::new(&bytes)).unwrap();
        assert_eq!(chunks.0.len(), 1);
        assert_eq!(chunks.0[0].id, 0x28);
        assert_eq!(issues.len(), 1);
        assert!(issues[0].contains("trailing chunk"), "{issues:?}");
    }
}
