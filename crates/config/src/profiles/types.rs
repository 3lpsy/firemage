use crate::Client;
use serde::{Deserialize, Serialize, de};
use std::{borrow::Borrow, fmt, ops::Deref, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProfileName(String);

impl ProfileName {
    pub const DEFAULT: &'static str = "default";

    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        Self::try_from(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for ProfileName {
    fn default() -> Self {
        Self(Self::DEFAULT.into())
    }
}

impl TryFrom<String> for ProfileName {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if firemage_wire::is_alias(&value) && !value.bytes().any(|byte| byte.is_ascii_uppercase()) {
            Ok(Self(value))
        } else {
            Err("server profile names must be lowercase aliases of 1-63 letters, digits or dashes, starting and ending with a letter or digit, and cannot look like an ID".into())
        }
    }
}

impl FromStr for ProfileName {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl From<ProfileName> for String {
    fn from(value: ProfileName) -> Self {
        value.0
    }
}

impl Borrow<str> for ProfileName {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for ProfileName {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ProfileName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(into = "Client")]
pub struct NamedProfile(Client);

impl NamedProfile {
    pub fn new(client: Client) -> Result<Self, String> {
        Self::try_from(client)
    }

    pub fn as_client(&self) -> &Client {
        &self.0
    }

    pub fn into_client(self) -> Client {
        self.0
    }
}

impl TryFrom<Client> for NamedProfile {
    type Error = String;

    fn try_from(client: Client) -> Result<Self, Self::Error> {
        if client.default_profile.is_some() || client.profiles.is_present() {
            Err("a server profile cannot contain default or profiles".into())
        } else {
            Ok(Self(client))
        }
    }
}

impl From<NamedProfile> for Client {
    fn from(profile: NamedProfile) -> Self {
        profile.0
    }
}

impl Deref for NamedProfile {
    type Target = Client;

    fn deref(&self) -> &Self::Target {
        self.as_client()
    }
}

impl<'de> Deserialize<'de> for NamedProfile {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = NamedProfile;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("server profile settings without nested profiles or default")
            }

            fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                Client::deserialize(de::value::MapAccessDeserializer::new(ProfileMap(map)))
                    .map(NamedProfile)
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

struct ProfileMap<M>(M);

impl<'de, M: de::MapAccess<'de>> de::MapAccess<'de> for ProfileMap<M> {
    type Error = M::Error;

    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        match self.0.next_key::<String>()? {
            Some(key) if matches!(key.as_str(), "default" | "profiles") => Err(de::Error::custom(
                "a server profile cannot contain default or profiles",
            )),
            Some(key) => seed
                .deserialize(de::value::StringDeserializer::<M::Error>::new(key))
                .map(Some),
            None => Ok(None),
        }
    }

    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.next_value_seed(seed)
    }
}
