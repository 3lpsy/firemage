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
        self.telemetry()
            .tracing
            .validate()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        self.updater().validate()?;
        self.rum().validate()?;
        if let Some(version) = self.outbound_configuration_version {
            firemage_errors::ensure_valid!(
                version == 1,
                "unsupported outbound configuration version"
            );
            firemage_errors::ensure_valid!(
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
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        if let Some(owner) = &self.outbound_proxy_owner {
            firemage_wire::ensure_asset_id(owner)?;
        }
        if let Some(outbound) = &self.oidc_outbound {
            outbound.validate()?;
        }
        if let Some(grants) = &self.socks_udp_relay_grants {
            firemage_errors::ensure_valid!(
                grants.len() <= 128,
                "at most 128 SOCKS UDP relay grants are allowed"
            );
            for grant in grants {
                grant.validate()?;
            }
        }
        self.session_ttl()?;
        self.api_token_max_ttl()?;
        self.session_max_lifetime()?;
        if let Some(grants) = &self.outbound_dns_delegations {
            firemage_errors::ensure_valid!(
                grants.len() <= 128,
                "at most 128 outbound DNS delegations are allowed"
            );
            for grant in grants {
                crate::grants::ensure_dns_delegation(grant)?;
            }
        }
        for host in self.outbound_private_hosts.iter().flatten() {
            firemage_errors::ensure_valid!(
                is_private_host_entry(host),
                "outbound_private_hosts entries must be host names, IP addresses or globs such as *.example.internal, got {host:?}"
            );
        }
        if let Some(path) = &self.firemage_guest_bin_path {
            firemage_errors::ensure_valid!(
                is_plain_absolute(path),
                "firemage_guest_bin_path must be an absolute path without traversal"
            );
        }
        firemage_errors::ensure_valid!(
            self.snapshot_max_bytes() > 0 && self.snapshot_max_bytes() <= 1024 * 1024 * 1024 * 1024,
            "snapshot_max_bytes must be positive and at most 1 TiB"
        );
        if let Some(path) = &self.snapshot_dir {
            firemage_errors::ensure_valid!(
                is_plain_absolute(path),
                "snapshot_dir must be an absolute directory without traversal"
            );
        }
        firemage_errors::ensure_valid!(
            self.asset_max_bytes() > 0 && self.seed_max_bytes() <= isize::MAX as u64 / 2,
            "asset_max_bytes must be positive and leave room for encoded boot inputs"
        );
        // Seed images reserve filesystem overhead within their separate 32 GiB capacity.
        firemage_errors::ensure_valid!(
            self.seed_max_bytes().div_ceil(1024 * 1024) * 5 / 4 + 16 <= 32768,
            "asset_max_bytes exceeds the 32 GiB seed disk capacity"
        );
        firemage_errors::ensure_valid!(
            is_plain_absolute(&self.kernel_dir()),
            "kernel_dir must be an absolute directory without traversal"
        );
        for roots in [&self.local_asset_roots, &self.external_socket_roots]
            .into_iter()
            .flatten()
        {
            firemage_errors::ensure_valid!(
                roots.len() <= 64 && roots.iter().all(|path| path.is_absolute()),
                "asset/socket roots must be at most 64 absolute directory paths"
            );
        }
        firemage_errors::ensure_valid!(
            is_plain_absolute(&self.asset_dir()),
            "asset_dir must be an absolute directory without traversal"
        );
        if let Some(path) = &self.log_path {
            firemage_errors::ensure_valid!(
                is_plain_absolute(path),
                "log_path must be an absolute file path without traversal"
            );
        }
        self.validate_limits()?;
        self.validate_unix_socket()?;
        firemage_errors::ensure_valid!(
            self.jailer_uid_base.is_some() == self.jailer_uid_count.is_some(),
            "jailer_uid_base and jailer_uid_count must be set together"
        );
        if let (Some(base), Some(count)) = (self.jailer_uid_base, self.jailer_uid_count) {
            firemage_errors::ensure_valid!(
                base >= 65536
                    && count > 0
                    && count <= 1048576
                    && base.checked_add(count).is_some_and(|end| end < u32::MAX),
                "invalid reserved jailer UID/GID range"
            );
        }
        if let Some(parent) = &self.jailer_cgroup_parent {
            firemage_errors::ensure_valid!(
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
            firemage_errors::ensure_valid!(
                args.len() <= 128
                    && args.iter().all(|arg| arg.len() <= 4096
                        && !arg.contains('\0')
                        && !matches!(arg.as_str(), "--api-sock" | "--no-api")
                        && !arg.starts_with("--api-sock=")),
                "invalid Firecracker arguments or API socket override"
            );
        }
        if let Some(client_id) = &self.oidc_client_id {
            firemage_errors::ensure_valid!(
                !client_id.trim().is_empty() && client_id.len() <= 1024,
                "invalid OIDC client ID"
            );
        }
        self.ensure_listener()?;
        firemage_errors::ensure_valid!(
            self.database().starts_with("sqlite:"),
            "database must be a SQLite URL"
        );
        firemage_errors::ensure_valid!(
            self.oidc_issuer.is_some() == self.oidc_client_id.is_some(),
            "OIDC issuer and client ID must be set together"
        );
        firemage_errors::ensure_valid!(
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
                    .map_err(|_| firemage_errors::invalid!("{name} must be an absolute URL"))?;
                let local = url.host_str().is_some_and(|host| {
                    host == "localhost"
                        || host
                            .trim_matches(['[', ']'])
                            .parse::<std::net::IpAddr>()
                            .is_ok_and(|ip| ip.to_canonical().is_loopback())
                });
                firemage_errors::ensure_valid!(
                    url.scheme() == "https"
                        || (name == "public_url" && url.scheme() == "http" && local),
                    "{name} requires HTTPS except on loopback"
                );
                firemage_errors::ensure_valid!(
                    url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none(),
                    "{name} cannot contain credentials, query or fragment"
                );
                if name == "public_url" {
                    firemage_errors::ensure_valid!(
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
            firemage_errors::ensure_valid!(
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
