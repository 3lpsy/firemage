use super::{NamedProfile, ProfileName};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ops::{Deref, DerefMut},
};

// An explicitly empty profile inventory must not fall back to the local built-in server.
#[derive(Debug, Default, Clone)]
pub struct Profiles {
    entries: BTreeMap<ProfileName, NamedProfile>,
    present: bool,
}

impl Profiles {
    pub fn is_present(&self) -> bool {
        self.present
    }

    pub fn is_absent_for_serializing(&self) -> bool {
        !self.present
    }

    pub fn into_inner(self) -> BTreeMap<ProfileName, NamedProfile> {
        self.entries
    }
}

impl From<BTreeMap<ProfileName, NamedProfile>> for Profiles {
    fn from(entries: BTreeMap<ProfileName, NamedProfile>) -> Self {
        Self {
            entries,
            present: true,
        }
    }
}

impl Deref for Profiles {
    type Target = BTreeMap<ProfileName, NamedProfile>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl DerefMut for Profiles {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.present = true;
        &mut self.entries
    }
}

impl Serialize for Profiles {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.entries.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Profiles {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        BTreeMap::deserialize(deserializer).map(Self::from)
    }
}

impl IntoIterator for Profiles {
    type Item = (ProfileName, NamedProfile);
    type IntoIter = std::collections::btree_map::IntoIter<ProfileName, NamedProfile>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a> IntoIterator for &'a Profiles {
    type Item = (&'a ProfileName, &'a NamedProfile);
    type IntoIter = std::collections::btree_map::Iter<'a, ProfileName, NamedProfile>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}
