use crate::{GrantOwner, GrantProxy};

/// Usernames follow the user rule and aliases the stored-alias rule, so pre-0.23 aliases qualify.
pub(crate) fn ensure_subject_names(owner: &GrantOwner, proxy: &GrantProxy) -> anyhow::Result<()> {
    if let GrantOwner::Username(username) = owner {
        firemage_wire::ensure_name(username)
            .map_err(|error| firemage_errors::invalid!("grant owner_username: {error}"))?;
    }
    if let GrantProxy::Alias(alias) = proxy {
        firemage_wire::ensure_asset_alias(alias)
            .map_err(|error| firemage_errors::invalid!("grant proxy_alias: {error}"))?;
    }
    Ok(())
}

/// DNS grants check their IDs and hosts in their own crate and their names here.
pub fn ensure_dns_delegation(grant: &crate::OutboundDnsDelegation) -> anyhow::Result<()> {
    grant.validate()?;
    ensure_subject_names(&grant.owner, &grant.proxy)
}
