use crate::Server;

/// Absolute, with only root and normal components: no `.`, `..` or prefix.
fn is_plain_absolute(path: &std::path::Path) -> bool {
    path.is_absolute()
        && path.components().all(|part| {
            matches!(
                part,
                std::path::Component::RootDir | std::path::Component::Normal(_)
            )
        })
}

impl Server {
    pub fn validate(&self) -> anyhow::Result<()> {
        self.updater().validate()?;
        if let Some(version) = self.outbound_configuration_version {
            anyhow::ensure!(version == 1, "unsupported outbound configuration version");
            anyhow::ensure!(
                self.egress_upstream.is_none() && self.outbound_proxy_owner.is_none(),
                "migrated configuration cannot use legacy egress_upstream or outbound_proxy_owner overrides"
            );
        }

        if let Some(hardware) = &self.hardware {
            hardware.ensure_valid()?;
        }
        firemage_unix_tunnel::validate_grants(
            self.unix_tunnel_grants.as_deref().unwrap_or_default(),
        )?;
        self.mount_policy().validate()?;
        self.credential_workers
            .clone()
            .unwrap_or_default()
            .validate()?;
        self.service_map_policy()
            .ensure_valid()
            .map_err(anyhow::Error::msg)?;
        if let Some(owner) = &self.outbound_proxy_owner {
            firemage_wire::ensure_asset_id(owner)?;
        }
        if let Some(outbound) = &self.oidc_outbound {
            outbound.validate()?;
        }
        if let Some(grants) = &self.socks_udp_relay_grants {
            anyhow::ensure!(
                grants.len() <= 128,
                "at most 128 SOCKS UDP relay grants are allowed"
            );
            for grant in grants {
                grant.validate()?;
            }
        }
        self.session_ttl()?;
        self.api_token_max_ttl()?;
        if let Some(grants) = &self.outbound_dns_delegations {
            anyhow::ensure!(
                grants.len() <= 128,
                "at most 128 outbound DNS delegations are allowed"
            );
            for grant in grants {
                crate::grants::ensure_dns_delegation(grant)?;
            }
        }
        for host in self.outbound_private_hosts.iter().flatten() {
            anyhow::ensure!(
                is_private_host_entry(host),
                "outbound_private_hosts entries must be host names, IP addresses or globs such as *.example.internal, got {host:?}"
            );
        }
        if let Some(path) = &self.firemage_guest_bin_path {
            anyhow::ensure!(
                is_plain_absolute(path),
                "firemage_guest_bin_path must be an absolute path without traversal"
            );
        }
        anyhow::ensure!(
            self.snapshot_max_bytes() > 0 && self.snapshot_max_bytes() <= 1024 * 1024 * 1024 * 1024,
            "snapshot_max_bytes must be positive and at most 1 TiB"
        );
        if let Some(path) = &self.snapshot_dir {
            anyhow::ensure!(
                is_plain_absolute(path),
                "snapshot_dir must be an absolute directory without traversal"
            );
        }
        anyhow::ensure!(
            self.asset_max_bytes() > 0 && self.seed_max_bytes() <= isize::MAX as u64 / 2,
            "asset_max_bytes must be positive and leave room for encoded boot inputs"
        );
        // Seed images reserve filesystem overhead within their separate 32 GiB capacity.
        anyhow::ensure!(
            self.seed_max_bytes().div_ceil(1024 * 1024) * 5 / 4 + 16 <= 32768,
            "asset_max_bytes exceeds the 32 GiB seed disk capacity"
        );
        anyhow::ensure!(
            is_plain_absolute(&self.kernel_dir()),
            "kernel_dir must be an absolute directory without traversal"
        );
        for roots in [&self.local_asset_roots, &self.external_socket_roots]
            .into_iter()
            .flatten()
        {
            anyhow::ensure!(
                roots.len() <= 64 && roots.iter().all(|path| path.is_absolute()),
                "asset/socket roots must be at most 64 absolute directory paths"
            );
        }
        anyhow::ensure!(
            is_plain_absolute(&self.asset_dir()),
            "asset_dir must be an absolute directory without traversal"
        );
        if let Some(path) = &self.log_path {
            anyhow::ensure!(
                is_plain_absolute(path),
                "log_path must be an absolute file path without traversal"
            );
        }
        anyhow::ensure!(
            !matches!(self.network_route_table(), 0 | 253 | 254 | 255),
            "network_route_table must exclude Linux built-in tables 0, 253, 254 and 255"
        );
        anyhow::ensure!(
            (1..=32_765).contains(&self.network_rule_priority()),
            "network_rule_priority must be 1-32765"
        );
        anyhow::ensure!(
            (1_000..=10_000_000).contains(&self.network_max_rows()),
            "network_max_rows must be 1000-10000000"
        );
        anyhow::ensure!(
            (1024 * 1024..=64 * 1024 * 1024 * 1024).contains(&self.network_pcap_max_bytes()),
            "network_pcap_max_bytes must be 1 MiB-64 GiB"
        );
        anyhow::ensure!(
            (1024 * 1024..=64 * 1024 * 1024 * 1024).contains(&self.serial_max_bytes()),
            "serial_max_bytes must be 1 MiB-64 GiB"
        );
        anyhow::ensure!(
            self.oci_cache_max_bytes() <= 16 * 1024 * 1024 * 1024 * 1024,
            "oci_cache_max_bytes must be at most 16 TiB"
        );
        self.validate_unix_socket()?;
        anyhow::ensure!(
            self.jailer_uid_base.is_some() == self.jailer_uid_count.is_some(),
            "jailer_uid_base and jailer_uid_count must be set together"
        );
        if let (Some(base), Some(count)) = (self.jailer_uid_base, self.jailer_uid_count) {
            anyhow::ensure!(
                base >= 65536
                    && count > 0
                    && count <= 1048576
                    && base.checked_add(count).is_some_and(|end| end < u32::MAX),
                "invalid reserved jailer UID/GID range"
            );
        }
        if let Some(parent) = &self.jailer_cgroup_parent {
            anyhow::ensure!(
                !parent.is_empty()
                    && parent.split('/').all(|part| !part.is_empty()
                        && part != "."
                        && part != ".."
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))),
                "invalid relative jailer cgroup parent"
            );
        }
        if let Some(upstream) = &self.egress_upstream {
            upstream.validate()?;
        }
        if let Some(args) = &self.firecracker_args {
            anyhow::ensure!(
                args.len() <= 128
                    && args.iter().all(|arg| arg.len() <= 4096
                        && !arg.contains('\0')
                        && !matches!(arg.as_str(), "--api-sock" | "--no-api")
                        && !arg.starts_with("--api-sock=")),
                "invalid Firecracker arguments or API socket override"
            );
        }
        if let Some(client_id) = &self.oidc_client_id {
            anyhow::ensure!(
                !client_id.trim().is_empty() && client_id.len() <= 1024,
                "invalid OIDC client ID"
            );
        }
        self.ensure_listener()?;
        anyhow::ensure!(
            self.database().starts_with("sqlite:"),
            "database must be a SQLite URL"
        );
        anyhow::ensure!(
            self.oidc_issuer.is_some() == self.oidc_client_id.is_some(),
            "OIDC issuer and client ID must be set together"
        );
        anyhow::ensure!(
            (self.oidc_client_secret.is_none() && self.oidc_ca_cert.is_none())
                || self.oidc_issuer.is_some(),
            "OIDC secret or CA certificate requires an issuer"
        );
        for (name, value) in [
            ("public_url", &self.public_url),
            ("oidc_issuer", &self.oidc_issuer),
        ] {
            if let Some(value) = value {
                let url = url::Url::parse(value)
                    .map_err(|_| anyhow::anyhow!("{name} must be an absolute URL"))?;
                let local = url.host_str().is_some_and(|host| {
                    host == "localhost"
                        || host
                            .trim_matches(['[', ']'])
                            .parse::<std::net::IpAddr>()
                            .is_ok_and(|ip| ip.to_canonical().is_loopback())
                });
                anyhow::ensure!(
                    url.scheme() == "https"
                        || (name == "public_url" && url.scheme() == "http" && local),
                    "{name} requires HTTPS except on loopback"
                );
                anyhow::ensure!(
                    url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none(),
                    "{name} cannot contain credentials, query or fragment"
                );
                if name == "public_url" {
                    anyhow::ensure!(
                        url.path() == "/",
                        "public_url must be an origin without a path"
                    );
                }
            }
        }
        for value in [
            &self.data_dir,
            &self.webui_dir,
            &self.oidc_ca_cert,
            &self.firecracker,
            &self.jailer,
            &self.unix_socket,
            &self.tls_cert,
            &self.tls_key,
        ]
        .into_iter()
        .flatten()
        {
            anyhow::ensure!(
                !value.as_os_str().is_empty(),
                "configuration paths cannot be empty"
            );
        }
        Ok(())
    }
}

// Egress rule host shapes, but a glob keeps its last label literal so no entry matches every name.
fn is_private_host_entry(host: &str) -> bool {
    firemage_egress_policy::is_host_pattern(host)
        && host
            .rsplit('.')
            .next()
            .is_some_and(|label| !label.contains('*'))
}
