Secret-safe formatting shared by native crates and WebAssembly.

- `Secret<T>` prints `<redacted>` in `Debug` and `Display` and serializes transparently, so wire, database and TOML formats do not change. `expose` is the only way to read it.
- `Redacted`, `Len` and `Items` are field placeholders for hand-written `Debug` impls that print shape only.
- `redact_url` keeps scheme, host, path and query keys and turns userinfo, query values and the fragment into `***`.
- `scrub` masks credentials in free text: URL userinfo and query values, `Bearer` and `Basic` values, `fm_` tokens and serde-quoted values. The log writers run it on every event; it borrows when nothing matches.
- `from_toml` and `toml_error` report `line L, column C: message` without the source excerpt the `toml` crate prints, with quoted values masked. `mask_values` does the same for a serde message.
- Depends on serde, toml and url only, so `wire` and `config` can use it in the web UI build.
