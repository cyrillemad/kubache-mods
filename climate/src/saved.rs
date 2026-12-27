//! Compounds of the mod that the game saves with a level or a chunk.

use std::sync::{Mutex, PoisonError, RwLock};

use mod_api::{
    AttachmentCodec, AttachmentDescriptor, AttachmentKey, Compound, Holder, LevelRef, Registrar,
    ServerHost, Tag,
};

/// One attachment type.
pub(crate) struct Saved {
    id: &'static str,
    key: RwLock<Option<AttachmentKey<Compound>>>,
    /// The failure that was logged last.
    told: Mutex<Option<String>>,
}

/// Why an attachment was neither read nor written.
#[derive(Debug, PartialEq)]
pub(crate) enum Refused {
    /// The game reads and writes attachments only of the level it is working on.
    OtherLevel,
    Failed(String),
}

impl Saved {
    pub const fn new(id: &'static str) -> Self {
        Saved {
            id,
            key: RwLock::new(None),
            told: Mutex::new(None),
        }
    }

    pub fn register(&self, registrar: &mut dyn Registrar) {
        match registrar.register_attachment_type(self.descriptor()) {
            Ok(key) => *self.key.write().unwrap_or_else(PoisonError::into_inner) = Some(key),
            Err(e) => log::error!("Kubache Climate: {} cannot be saved: {e:?}", self.id),
        }
    }

    fn descriptor(&self) -> AttachmentDescriptor<Compound> {
        let codec = AttachmentCodec {
            encode: |data: &Compound, _| Ok(Some(data.clone())),
            decode: |data, _| Ok(data.clone()),
        };
        AttachmentDescriptor::new(self.id, Compound::new).serialize(codec)
    }

    /// The value `holder` of `level` has, if any.
    pub fn read(
        &self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        holder: Holder,
    ) -> Result<Option<Compound>, Refused> {
        let key = self.key(host, level)?;
        key.get_existing(host, holder, |data| data.cloned())
            .map_err(|e| self.failed(e))
    }

    pub fn write(
        &self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        holder: Holder,
        data: Compound,
    ) -> Result<(), Refused> {
        let key = self.key(host, level)?;
        key.set(host, holder, data).map_err(|e| self.failed(e))
    }

    /// A `Holder` names no level: with another one in place the data would land there.
    fn key(
        &self,
        host: &dyn ServerHost,
        level: LevelRef,
    ) -> Result<AttachmentKey<Compound>, Refused> {
        if !level.in_place(host) {
            return Err(Refused::OtherLevel);
        }
        self.registered()
            .ok_or_else(|| Refused::Failed(format!("{} is not registered", self.id)))
    }

    #[cfg(not(test))]
    fn registered(&self) -> Option<AttachmentKey<Compound>> {
        self.key
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The fixture knows one attachment type at a time.
    #[cfg(test)]
    fn registered(&self) -> Option<AttachmentKey<Compound>> {
        let descriptor = self.descriptor();
        Some(mod_api::testing::install_attachment_fixture(
            "kubache_climate",
            descriptor,
        ))
    }

    /// Logs a failure of `what` unless it is the one that was logged last: a full disk would fill
    /// the log with every chunk.
    pub fn log(&self, refused: &Refused, what: &str) {
        if self.is_news(refused) {
            log::error!("Kubache Climate: {what}: {refused:?}");
        }
    }

    fn is_news(&self, refused: &Refused) -> bool {
        let Refused::Failed(reason) = refused else {
            return false;
        };
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let news = told.as_ref() != Some(reason);
        *told = Some(reason.clone());
        news
    }

    fn failed(&self, error: impl std::fmt::Debug) -> Refused {
        Refused::Failed(format!("{}: {error:?}", self.id))
    }
}

pub(crate) fn get<'a>(data: &'a Compound, key: &str) -> Option<&'a Tag> {
    data.get(&key.into())
}

pub(crate) fn put(data: &mut Compound, key: &str, value: Tag) {
    data.insert(key.into(), value);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_told_once_until_it_changes() {
        let saved = Saved::new("kubache_climate:test");
        let failed = |why: &str| Refused::Failed(why.to_owned());
        assert!(saved.is_news(&failed("full")));
        assert!(!saved.is_news(&failed("full")));
        assert!(saved.is_news(&failed("locked")));
        // Another level in place is no failure.
        assert!(!saved.is_news(&Refused::OtherLevel));
    }
}
