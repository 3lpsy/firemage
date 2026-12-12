use crate::Runtime;
use firemage_errors::ExpectedContext;
use firemage_wire::{NetworkAttachment, NetworkSpec, VmSpec};
use std::{collections::BTreeSet, net::IpAddr};

impl Runtime {
    /// Fills omitted guest addresses and MAC: an edit inherits the stored values, the rest is
    /// allocated. Callers hold the `networks` lock until the spec is persisted.
    pub(crate) async fn assign_network_identity(
        &self,
        owner: &str,
        spec: &mut VmSpec,
        previous: Option<&VmSpec>,
        except: Option<&str>,
    ) -> anyhow::Result<()> {
        let Some(attachment) = &mut spec.network else {
            return Ok(());
        };
        if let Some(old) = previous.and_then(|previous| previous.network.as_ref()) {
            inherit(attachment, old);
        }
        let row = firemage_queries::network(&self.db, owner, &attachment.network).await?;
        let net: NetworkSpec = serde_json::from_str(&row.spec)?;
        net.ensure_attachable(attachment)?;
        if attachment.is_partial(&net) {
            let (reserved, macs) = self.address_reservations(except).await?;
            fill(&net, attachment, &reserved, &macs)?;
            if let Some(vm) = except {
                tracing::debug!(vm, log_source = "network", address = ?attachment.address, address6 = ?attachment.address6, "network address assigned");
            }
        }
        Ok(())
    }
}

/// Omitted addresses keep the stored ones on the same network; an omitted MAC always does.
fn inherit(attachment: &mut NetworkAttachment, old: &NetworkAttachment) {
    if attachment.network == old.network {
        attachment.address = attachment.address.or(old.address);
        attachment.address6 = attachment.address6.or(old.address6);
    }
    if attachment.mac.is_none() {
        attachment.mac.clone_from(&old.mac);
    }
}

/// Allocates each enabled family's missing address and a missing MAC; present values stay.
pub(crate) fn fill(
    net: &NetworkSpec,
    attachment: &mut NetworkAttachment,
    reserved: &BTreeSet<IpAddr>,
    macs: &BTreeSet<String>,
) -> anyhow::Result<()> {
    if net.subnet.is_some() && attachment.address.is_none() {
        attachment.address = Some(crate::addressing::suggest_address(net, reserved).expected(
            firemage_errors::Kind::Conflict,
            "network has no unused IPv4 guest addresses",
        )?);
    }
    if net.subnet6.is_some() && attachment.address6.is_none() {
        attachment.address6 = Some(crate::addressing::suggest_address6(net, reserved).expected(
            firemage_errors::Kind::Conflict,
            "network has no unused IPv6 guest addresses",
        )?);
    }
    if attachment.mac.is_none() {
        attachment.mac = Some(random_mac(macs));
    }
    Ok(())
}

/// A locally administered unicast MAC (`02:` and 40 random bits) not used by any VM.
fn random_mac(taken: &BTreeSet<String>) -> String {
    loop {
        let bytes = *uuid::Uuid::new_v4().as_bytes();
        let mac = format!(
            "02:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4]
        );
        if !taken.contains(&mac) {
            return mac;
        }
    }
}

#[cfg(test)]
mod tests;
