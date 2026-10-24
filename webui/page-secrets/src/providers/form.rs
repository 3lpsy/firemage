use firemage_wire::{CredentialProvider, CredentialProviderInput, ProviderSource};

#[derive(Clone, Default)]
pub struct ProviderForm {
    pub name: String,
    pub metadata: bool,
    pub access: String,
    pub secret: String,
    pub token: String,
    pub profile: String,
    pub preserved_source: Option<ProviderSource>,
}
impl ProviderForm {
    pub fn from_provider(row: &CredentialProvider) -> Self {
        let mut form = Self {
            name: row.input.name.clone(),
            ..Self::default()
        };
        match &row.input.source {
            ProviderSource::VaultKv(_) => form.preserved_source = Some(row.input.source.clone()),
            ProviderSource::StoredAws {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
            } => {
                form.access = access_key_secret.clone();
                form.secret = secret_key_secret.clone();
                form.token = session_token_secret.clone().unwrap_or_default();
            }
            ProviderSource::Ec2ImdsV2 { profile } => {
                form.metadata = true;
                form.profile = profile.clone();
            }
        }
        form
    }
    /// The validated input; `previous` is the stored name an edit may keep.
    pub fn input(&self, previous: Option<&str>) -> Result<CredentialProviderInput, String> {
        let name = self.name.trim();
        firemage_wire::ensure_alias_change("credential provider name", name, previous)
            .map_err(|e| e.to_string())?;
        let source = if let Some(source) = &self.preserved_source {
            source.clone()
        } else if self.metadata {
            ProviderSource::Ec2ImdsV2 {
                profile: self.profile.trim().into(),
            }
        } else {
            ProviderSource::StoredAws {
                access_key_secret: self.access.clone(),
                secret_key_secret: self.secret.clone(),
                session_token_secret: (!self.token.is_empty()).then(|| self.token.clone()),
            }
        };
        let input = CredentialProviderInput {
            name: name.into(),
            source,
        };
        input.validate().map_err(|e| e.to_string())?;
        Ok(input)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
