Shared JSON/TOML contracts for VM management, authentication and guest setup.

- VM specifications default to jailed host isolation; trusted and external modes require explicit selection.
- Validates resource limits, boot inputs, guest paths, environment references, network attachments and OCI workload argv overrides.
- `VmKind` (`persistent` or `job`, legacy `keep-alive`/`one-shot` accepted) with the implied default for older documents; `RunOverrides` merge over a spec and are validated as the effective spec; `Run` rows carry state, exit code and recorded overrides.
- Carries secret references without secret values; reusable egress catalogs use owner-scoped UUID references, aliases and optimistic revisions. Egress/signing contracts remain WASM-compatible.
- OCI assets accept tags or SHA-256 references and bounded disk sizes; registry basic/bearer credentials and custom CAs use vault references, with an explicit HTTPS token realm when needed.
- Host allowlists and operational prerequisites are enforced by the runtime rather than these transport types.
- Kernel and guest-file metadata expose filenames, sizes and references or inode ownership and permissions.
- `VmConfigDocument::ensure_portable(allow_local)` is the shared portability gate; `HostSummary`, `ActivityEntry`, `EgressStatus`, `AttachmentView`, `LogStream`/`LogPage` and `VmAction::label` are shared by the API and the CLI.
- `MonitoringSpec` (`network`, `level` metadata or pcap) on the VM spec and in `RunOverrides`; `NetworkEvent`, `NetworkEventFilter` (validated comma kinds, bounded text, keyset cursor), `NetworkSummary`, `NetworkTraffic` and `NetworkClear` are the monitoring contracts; `Run` carries `network_rows` and `network_bytes`.
