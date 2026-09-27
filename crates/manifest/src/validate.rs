use crate::{Resolved, ensure_env_name};

/// A local file or an import URL, never both.
fn ensure_one_source(what: &str, file: bool, url: bool) -> anyhow::Result<()> {
    anyhow::ensure!(file != url, "{what} needs exactly one of file or url");
    Ok(())
}

impl Resolved {
    /// Offline checks: the file and environment rules of the on-disk schema, then the shared
    /// document validation with local disks allowed. Returns warnings (referenced environment
    /// variables that are unset right now); errors are hard failures.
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
        }
        for secret in &self.secrets {
            ensure_env_name(&secret.env)?;
        }
        let document = self.document();
        document.validate(true)?;
        // Direct apply resolves a policy's upstream proxy inside the manifest, so the
        // reference is checked here rather than against a catalog.
        for policy in &document.egress {
            if let Some(alias) = &policy.upstream_proxy {
                anyhow::ensure!(
                    document.upstream_proxies.iter().any(|p| &p.alias == alias),
                    "egress {} references unknown upstream proxy {alias:?}",
                    policy.alias
                );
            }
        }
        Ok(self
            .secrets
            .iter()
            .filter(|secret| std::env::var_os(&secret.env).is_none())
            .map(|secret| {
                format!(
                    "secret {} reads unset environment variable {}",
                    secret.name, secret.env
                )
            })
            .collect())
    }
}
