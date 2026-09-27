Server/client TOML configuration, CLI/environment precedence, and managed edits.

- Explicit CLI values override environment, then file settings and defaults.
- Server edits use revision checks, redact private values, and report restart requirements.
- Session TTL applies live; upstream proxy defaults and listener changes require restart.
- Executables, host paths, identity ranges and privilege permissions are deployment-owned; API edits cannot change them.
- Unix listeners default to `0600`; shared access requires explicit `0660` and a numeric group ID.
- `network_max_rows`, `network_pcap_max_bytes` and `network_pcap_full` bound network monitoring; all three require a restart and `direct init` accepts them.
- `extraction_isolation` (`full`, `namespaces`, `none`) selects the sandbox around guest disk reads; it is a host setting the API refuses to edit. `[client]` settings live in `client.rs`.
