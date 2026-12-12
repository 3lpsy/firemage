//! A second pass over the manifest text that types the `config` of every `[[vms]]` entry
//! without `base`, so its errors keep TOML line positions.
use crate::{Manifest, VmConfig};
use firemage_errors::ExpectedContext;
use firemage_wire::VmConfigDocument;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::fmt;

type Documents = Vec<Option<VmConfigDocument>>;

pub(crate) fn type_configs(text: &str, manifest: &mut Manifest) -> anyhow::Result<()> {
    let typed: Vec<bool> = manifest
        .vms
        .iter()
        .map(|vm| vm.base.is_none() && vm.config.is_some())
        .collect();
    if !typed.contains(&true) {
        return Ok(());
    }
    let documents = Top(&typed)
        .deserialize(toml::Deserializer::new(text))
        .map_err(|error| firemage_redact::toml_error(&error, text))
        .context_invalid("invalid manifest TOML")?;
    for (vm, document) in manifest.vms.iter_mut().zip(documents) {
        if let Some(document) = document {
            vm.config = Some(VmConfig::Document(Box::new(document)));
        }
    }
    Ok(())
}

/// The manifest table: only `vms` is read, every other key is skipped.
struct Top<'a>(&'a [bool]);
/// The `vms` array, one flag per entry saying whether its `config` is typed.
struct Vms<'a>(&'a [bool]);
struct Vm(bool);

impl<'de> DeserializeSeed<'de> for Top<'_> {
    type Value = Documents;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Documents, D::Error> {
        deserializer.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for Top<'_> {
    type Value = Documents;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a manifest table")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Documents, A::Error> {
        let mut documents = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            if key == "vms" {
                documents = map.next_value_seed(Vms(self.0))?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(documents)
    }
}

impl<'de> DeserializeSeed<'de> for Vms<'_> {
    type Value = Documents;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Documents, D::Error> {
        deserializer.deserialize_seq(self)
    }
}
impl<'de> Visitor<'de> for Vms<'_> {
    type Value = Documents;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an array of VM entries")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Documents, A::Error> {
        let mut documents = Vec::with_capacity(self.0.len());
        for typed in self.0 {
            match seq.next_element_seed(Vm(*typed))? {
                Some(document) => documents.push(document),
                None => break,
            }
        }
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(documents)
    }
}

impl<'de> DeserializeSeed<'de> for Vm {
    type Value = Option<VmConfigDocument>;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for Vm {
    type Value = Option<VmConfigDocument>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a VM entry")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut document = None;
        while let Some(key) = map.next_key::<String>()? {
            if self.0 && key == "config" {
                document = Some(map.next_value()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(document)
    }
}
