# firemage-guest-protocol

Bounded JSON framing shared by the guest shell service, the server relay and API clients. WASM-safe (serde and base64 only).

- `frame.rs`: a four-byte big-endian length followed by tagged JSON, limited to 64 KiB; terminal bytes are base64, input at most 16 KiB per frame.
- `messages.rs`: `Open` (version 1) stays for plain shells so older helpers keep working; `Attach` (version 2) adds a user and a named session; `Detach`, `List` and `Kill` manage named sessions, answered by `Detached`, `Sessions` and `Killed`. `Exit` carries `signal` when the process was killed; older frames omit it.
- `validate.rs`: `validate_open`, `validate_attach`, `validate_command` (non-empty, 64 args, 4 KiB each, 16 KiB total, no NUL), `validate_user` (passwd-style name or decimal uid) and `validate_size`. The server and the guest both call them.
- `volumes.rs`: `GuestVolume` and the name and path rules both the host spec and the guest `--volumes` mode enforce: label-safe names, normalized paths outside reserved trees, at most eight, none nested.
- `sessions.rs`: `SessionInfo` (program only, never the full argv) with `validate` for hosts reading an untrusted list; `limits.rs`: `TerminalConfig` and the shared bounds; `modes.rs`: `TerminalModes`, which follows the alternate screen and replayed modes across chunks.
