Offline schema for manifests: kernels, assets, networks, upstream proxies, egress policies, secrets and VMs in one TOML, applied by `firemage direct apply` in-process or by `firemage manifest apply` through a server.

- Every section holds the same shapes the API takes, inline or as `file = "relative/path.toml"`; `RelPath` refuses absolute paths, `..` and anything resolving outside the manifest directory.
- `${VAR}` is interpolated in the manifest and in every referenced TOML document (`read_toml`, bounded reads); `parse_raw` skips it for `manifest add|remove`, which rewrite the file, and `escape` is the inverse that export applies.
- Secrets name an environment variable, a value file (absolute or relative to the declaring file) or neither (the secret must exist), never a value; `{ file }` entries reference declaration files. `SecretEntry::value` reads a value bounded by the vault cap; `Resolved::validate` returns unset variables and missing files as warnings.
- `load` -> `Loaded::resolve` -> `Resolved::validate`: the file and environment rules live here, everything else (shapes, uniqueness, cross references, the portability gate with `Asset::Local` allowed, `overrides` only on Jobs) is `firemage_wire::ManifestDocument::validate`.
- `Resolved::document()` is the wire `ManifestDocument` (file references dropped, secrets as names); `Resolved::plan()` adds the `Upload`s a client pushes first.
- Remote assets retain optional digest pins, Secret-backed header/Basic/SigV4/SSH authentication and Git ref/submodule options. Git assets need no filename; local uploads cannot carry remote source options. VM attachments retain refresh, installation and directory policies.
- Rule and tunnel upstream references are proxy aliases; validation checks every reference and export preserves mixed routes and explicit per-rule WebSocket settings.
- A `[[vms]]` entry is a `file`, a typed inline `config`, or a partial `base` that `config` merges over (tables by key, everything else replaces) and `append` extends (arrays concatenated). `parse` types inline configs without `base` in a second pass over the text (`vm/typed.rs`) so their errors keep TOML positions.
- `Output` and `PolicyEntry` are the wire `ManifestOutput` and `ManifestPolicy` under their schema names.
- `Manifest::add_*`/`remove` back the `firemage manifest` verbs and serialize to stable TOML.
- No database or runtime dependency; `apply` and `export` live in the CLI.
- Mount definitions and credential providers are inline or file-backed sections. Mount source provider/proxy references and VM mount attachments resolve by catalog name during apply.
- Service maps accept inline or file-backed definitions; named VM route references and TLS secret declarations are validated offline.
