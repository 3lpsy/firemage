use crate::Resolved;

/// A local file or an import URL, never both.
fn ensure_one_source(what: &str, file: bool, url: bool) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(file != url, "{what} needs exactly one of file or url");
    Ok(())
}

impl Resolved {
    /// Offline checks: the file and environment rules of the on-disk schema, then the shared
    /// document validation with local disks allowed. Returns warnings (secret variables unset
    /// or value files missing right now); errors are hard failures.
    pub fn validate(&self) -> anyhow::Result<Vec<String>> {
        for kernel in &self.kernels {
            ensure_one_source(
                &format!("kernel {}", kernel.name),
                kernel.file.is_some(),
                kernel.url.is_some(),
            )?;
        }
        for asset in &self.assets {
            ensure_one_source(
                &format!("asset {}", asset.alias),
                asset.file.is_some(),
                asset.url.is_some(),
            )?;
            if asset.file.is_some() {
                firemage_wire::FileAssetUpload {
                    alias: asset.alias.clone(),
                    filename: asset.filename.clone(),
                }
                .validate()?;
            }
        }
        for secret in &self.secrets {
            secret.ensure_valid()?;
        }
        let document = self.document();
        document.validate(true)?;
        // Offline validation resolves every rule and tunnel proxy inside the manifest.
        for policy in &document.egress {
            for alias in policy.policy.proxy_references() {
                firemage_errors::ensure_valid!(
                    document.upstream_proxies.iter().any(|p| p.alias == alias),
                    "egress {} references unknown upstream proxy {alias:?}",
                    policy.alias
                );
            }
        }
        for connection in document
            .kernels
            .iter()
            .filter_map(|row| row.connection.as_ref())
            .chain(
                document
                    .assets
                    .iter()
                    .filter_map(|row| row.connection.as_ref()),
            )
            .chain(
                document
                    .vms
                    .iter()
                    .flat_map(|row| row.config.vm.resource_connections()),
            )
        {
            if let firemage_wire::OutboundRoute::Proxy { proxy } = &connection.route {
                firemage_errors::ensure_valid!(
                    document
                        .upstream_proxies
                        .iter()
                        .any(|row| row.alias == *proxy),
                    "resource references unknown upstream proxy {proxy:?}"
                );
            }
        }
        Ok(self
            .secrets
            .iter()
            .filter_map(crate::SecretEntry::warning)
            .collect())
    }
}
