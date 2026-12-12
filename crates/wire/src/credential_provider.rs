pub use firemage_credentials_types::{ProviderCapability, ProviderSource};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialProviderInput {
    pub name: String,
    pub source: ProviderSource,
}
impl CredentialProviderInput {
    pub fn validate(&self) -> anyhow::Result<()> {
        crate::ensure_name(&self.name)?;
        self.source
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialProviderUpdate {
    pub revision: u64,
    #[serde(flatten)]
    pub input: CredentialProviderInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialProvider {
    pub id: String,
    pub owner_id: String,
    pub revision: u64,
    #[serde(flatten)]
    pub input: CredentialProviderInput,
}
