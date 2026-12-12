use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const MAX_EGRESS_POLICIES: usize = 32;

/// Ordered references retain input provenance so old full-spec clients cannot erase a list.
#[derive(Clone, Debug, Default)]
pub struct PolicyAttachments {
    ids: Vec<String>,
    explicit_list: bool,
}

impl PolicyAttachments {
    pub fn is_explicit_list(&self) -> bool {
        self.explicit_list
    }

    pub fn into_vec(self) -> Vec<String> {
        self.ids
    }

    pub fn ensure_valid(
        &self,
        validate: impl Fn(&str) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            self.ids.len() <= MAX_EGRESS_POLICIES,
            "at most 32 egress policies may be attached"
        );
        let mut seen = std::collections::BTreeSet::new();
        for id in &self.ids {
            validate(id)?;
            firemage_errors::ensure_valid!(
                seen.insert(id),
                "duplicate egress policy attachment: {id}"
            );
        }
        Ok(())
    }
}

impl From<Vec<String>> for PolicyAttachments {
    fn from(ids: Vec<String>) -> Self {
        Self {
            ids,
            explicit_list: true,
        }
    }
}

impl std::ops::Deref for PolicyAttachments {
    type Target = [String];
    fn deref(&self) -> &Self::Target {
        &self.ids
    }
}

impl PartialEq for PolicyAttachments {
    fn eq(&self, other: &Self) -> bool {
        self.ids == other.ids
    }
}
impl Eq for PolicyAttachments {}

impl Serialize for PolicyAttachments {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.ids.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PolicyAttachments {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            List(Vec<String>),
            Legacy(Option<String>),
        }
        Ok(match Input::deserialize(deserializer)? {
            Input::List(ids) => ids.into(),
            Input::Legacy(id) => Self {
                ids: id.into_iter().collect(),
                explicit_list: false,
            },
        })
    }
}
