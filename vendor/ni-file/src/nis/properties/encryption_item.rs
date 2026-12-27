use std::io::Cursor;

use crate::{
    nis::{ItemData, ItemType},
    read_bytes::ReadBytesExt,
    NIFileError,
};

use super::subtree_item::SubtreeItem;

/// A container for compressed presets.
#[derive(Debug)]
pub struct EncryptionItem {
    pub subtree: SubtreeItem,
    pub is_encrypted: bool,
}

impl std::convert::TryFrom<&ItemData> for EncryptionItem {
    type Error = NIFileError;

    fn try_from(frame: &ItemData) -> Result<Self, NIFileError> {
        let got = frame.header.item_type();
        if got != ItemType::EncryptionItem {
            return Err(NIFileError::ItemWrapError {
                expected: ItemType::EncryptionItem,
                got,
            });
        }

        Self::read_with_key(frame, None)
    }
}

impl EncryptionItem {
    pub fn read_with_key(
        frame: &ItemData,
        key: Option<&dyn super::subtree_item::LibraryKey>,
    ) -> Result<Self, NIFileError> {
        let subtree_frame = frame
            .child()
            .ok_or(NIFileError::Static("Missing preset subtree"))?;
        let mut reader = Cursor::new(&frame.data);
        if reader.read_u32_le()? != 1 {
            return Err(NIFileError::Static("Unsupported encryption item version"));
        }
        let is_encrypted_flag = reader.read_bool()?;
        // Try plain FastLZ first, falling back to `key` if plain fails rather
        // than trusting byte 4 blindly (real NI presets can carry flag=1 on
        // plain subtrees or flag=0 on keyed ones).
        let (subtree, used_key) =
            match SubtreeItem::read_with_key_info(Cursor::new(&subtree_frame.data), key) {
                Ok(pair) => pair,
                Err(_) if is_encrypted_flag && key.is_none() => {
                    return Err(NIFileError::Static(
                        "Encrypted preset needs local library access data",
                    ));
                }
                Err(err) => return Err(err),
            };
        Ok(Self {
            subtree,
            is_encrypted: used_key || (is_encrypted_flag && key.is_none()),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{fs::File, io::Read};

    use super::*;

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn test_authorization_read() -> Result<(), NIFileError> {
        let mut file =
            File::open("tests/data/Containers/NIS/objects/EncryptionItem/000-EncryptionItem")?;

        let item = ItemData::read(&file)?;
        let _enc = EncryptionItem::try_from(&item)?;

        // ensure the read completed
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)?;
        assert_eq!(buf.len(), 0, "Excess data found");

        Ok(())
    }
}
