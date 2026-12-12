/// The instrumentation scope of every span this crate starts. The exporter drops any other.
pub const SCOPE: &str = "firemage.explicit";

/// Declares the vocabulary: one line per unit, its span name and, for a unit that leaves the
/// process, the kind of service it reaches.
macro_rules! operations {
    ($($(#[$doc:meta])* $variant:ident => $name:literal $(, $destination:literal)?;)+) => {
        /// A unit of work worth a span. The list is closed: a span is named by one of these
        /// and by nothing a request, a VM or a guest supplies.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Operation {
            $($(#[$doc])* $variant,)+
        }

        impl Operation {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The span's name, and the `op` field of the lines logged inside it.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }

            /// The kind of service the unit calls, for one that leaves the process.
            pub fn destination(self) -> Option<&'static str> {
                match self {
                    $(Self::$variant => operations!(@destination $($destination)?),)+
                }
            }
        }
    };
    (@destination $destination:literal) => { Some($destination) };
    (@destination) => { None };
}

operations! {
    /// Live updates, egress, services and hardware brought back after a restart.
    StartupRecovery => "startup.recovery";
    /// The database brought up to date at start.
    StartupMigrations => "startup.migrations";

    /// VM lifecycle, one unit per requested transition.
    VmCreate => "vm.create";
    VmEdit => "vm.edit";
    VmDuplicate => "vm.duplicate";
    VmDelete => "vm.delete";
    /// A VM made ready to boot without booting it.
    VmPrepare => "vm.prepare";
    /// A VM's inputs staged and its VMM configured, under a prepare or a start.
    VmConfigure => "vm.configure";
    VmStart => "vm.start";
    VmPause => "vm.pause";
    VmResume => "vm.resume";
    VmShutdown => "vm.shutdown";
    VmStop => "vm.stop";
    VmRestart => "vm.restart";
    VmRefresh => "vm.refresh";
    VmSnapshot => "vm.snapshot";
    VmRestore => "vm.restore";
    VmMetadata => "vm.metadata";
    VmRebuild => "vm.rebuild";
    /// A refresh-loop pass that changed one VM's state or error, or newly failed.
    VmReconcile => "vm.reconcile";
    /// A declared manifest applied: VMs, networks, policies and assets.
    ManifestApply => "manifest.apply";

    /// An OCI image pulled into the cache and converted to a root disk.
    ImageFetch => "image.fetch";
    /// A remote asset or a kernel imported into its catalog.
    AssetImport => "asset.import";
    /// A file asset's source checked and refreshed.
    AssetRefresh => "asset.refresh";

    /// A VM's synchronized mounts started, or restarted after a failure.
    MountSync => "mount.sync";
    /// One request of a mount's sync worker served by its object-store broker.
    MountTransfer => "mount.transfer";
    /// A mount taken off a running VM.
    MountDetach => "mount.detach";
    /// A service map's relays and targets started for a VM.
    ServiceMapStart => "svcmap.start";
    /// A hardware grant attached to a running VM.
    HardwareAttach => "hardware.attach";
    /// A hardware grant the VM held before attached again, such as after a replug.
    HardwareReconnect => "hardware.reconnect";
    /// A hardware grant taken back from its VM and the host device restored.
    HardwareDetach => "hardware.detach";
    /// A web shell or terminal session, from its upgrade to its close.
    ShellSession => "shell.session";
    /// A server update verified and installed.
    UpdateInstall => "update.install";

    /// Background work, one unit per pass that had something to do.
    WorkerLogPrune => "worker.log_prune";
    WorkerRunRetention => "worker.run_retention";
    WorkerNetworkRecovery => "worker.network_recovery";
    WorkerCredentialRefresh => "worker.credential_refresh";
    /// A sandboxed worker process launched, inside the unit that needed it.
    WorkerSpawn => "worker.spawn";

    /// Calls to the OpenID provider.
    OidcDiscovery => "oidc.discovery", "openid";
    OidcToken => "oidc.token", "openid";
    OidcJwks => "oidc.jwks", "openid";
    /// Calls to an OCI registry.
    RegistryAuth => "registry.auth", "registry";
    RegistryManifest => "registry.manifest", "registry";
    RegistryBlob => "registry.blob", "registry";
    /// A download from an HTTP origin: a remote asset, a kernel or a file asset's URL.
    HttpDownload => "http.download", "http";
    /// A Git source fetched for a file asset.
    GitFetch => "git.fetch", "git";
    /// Calls to a mount's object store.
    StorageList => "s3.list", "s3";
    StorageGet => "s3.get", "s3";
    StoragePut => "s3.put", "s3";
    StorageDelete => "s3.delete", "s3";
    /// A secret read from the secret store.
    SecretRead => "vault.read", "vault";
    /// Credentials read from the instance metadata service.
    MetadataCredentials => "imds.credentials", "imds";
    /// The release feed and its artifacts, for the updater.
    UpdateCheck => "update.check", "release";
    UpdateDownload => "update.download", "release";
    /// One guest request relayed by the egress gateway to its upstream.
    EgressRequest => "egress.request", "upstream";
    /// One request to a VM's Firecracker API socket.
    FirecrackerRequest => "firecracker.request", "firecracker";
    /// The jailer or Firecracker process started for a VM.
    FirecrackerSpawn => "firecracker.spawn", "firecracker";
    /// One call to the guest agent over vsock.
    GuestCall => "guest.call", "guest";
}

impl Operation {
    /// Whether a span name is one of the vocabulary's.
    pub fn is_name(name: &str) -> bool {
        Self::ALL.iter().any(|operation| operation.name() == name)
    }

    /// Whether a value is a destination kind some unit names.
    pub fn is_destination(kind: &str) -> bool {
        Self::ALL
            .iter()
            .any(|operation| operation.destination() == Some(kind))
    }

    /// Whether the unit leaves the process: its span is a client's.
    pub(crate) fn is_outbound(self) -> bool {
        self.destination().is_some()
    }
}
