use firemage_wire::{CredentialProvider, ProviderSource};

pub fn source_label(source: &ProviderSource) -> &'static str {
    match source {
        ProviderSource::VaultKv(_) => "Vault",
        ProviderSource::StoredAws { .. } => "Stored secrets",
        ProviderSource::Ec2ImdsV2 { .. } => "EC2 instance profile",
    }
}

/// What a provider refers to: its secret names, or the instance profile.
pub fn source_detail(source: &ProviderSource) -> String {
    match source {
        ProviderSource::Ec2ImdsV2 { profile } => profile.clone(),
        source => source.secret_names().join(", "),
    }
}

/// Providers that refer to the secret `name`, including as an optional session token.
pub fn providers_using<'a>(
    name: &str,
    providers: &'a [CredentialProvider],
) -> Vec<&'a CredentialProvider> {
    providers
        .iter()
        .filter(|provider| provider.input.source.secret_names().contains(&name))
        .collect()
}

#[cfg(test)]
#[path = "tests/references_tests.rs"]
mod tests;
