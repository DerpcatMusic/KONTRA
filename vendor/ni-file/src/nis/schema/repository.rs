use crate::{
    nis::{ItemContainer, ItemType, RepositoryRoot},
    Error,
};

use super::nis_object::NISObject;

#[derive(Debug)]
pub struct Repository(ItemContainer);

impl Repository {
    pub fn repository_root(&self) -> Option<Result<RepositoryRoot, Error>> {
        self.0
            .find_item::<RepositoryRoot>(&ItemType::RepositoryRoot)
    }

    pub fn children(&self) -> &Vec<ItemContainer> {
        &self.0.children
    }

    pub fn infer_schema(&self) -> NISObject {
        if let Some(preset) = self.0.find(&ItemType::BNISoundPreset) {
            return preset.into();
        }
        if let Some(app) = self.0.find(&ItemType::AppSpecific) {
            return app.into();
        }
        if let Some(chunk) = self.0.find(&ItemType::PresetChunkItem) {
            return chunk.into();
        }
        if let Some(child) = self.0.children.first() {
            child.into()
        } else {
            NISObject::Unknown
        }
    }
}

impl From<ItemContainer> for Repository {
    fn from(ic: ItemContainer) -> Self {
        Self(ic)
    }
}

// impl std::convert::TryFrom<ItemContainer> for Repository {
//     type Error = Error;
//
//     fn try_from(i: ItemContainer) -> Result<Self, Self::Error> {
//         Ok(Self(i))
//     }
// }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs vendor/ni-file/test-data, which is not in the repository"]
    fn ni_container_read_test() -> Result<(), Error> {
        let file = std::fs::File::open("tests/filetype/NISD/kontakt/7.1.3.0/000-default.nki")?;
        let ic = ItemContainer::read(file)?;
        let repository: Repository = ic.into();
        repository.repository_root().unwrap()?;
        Ok(())
    }
}
