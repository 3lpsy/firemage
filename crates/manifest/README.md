Offline schema for manifests: kernels, assets, networks, upstream proxies, egress policies, secrets and VMs in one TOML, applied by `firemage direct apply` in-process or by `firemage manifest apply` through a server.

- Every section holds the same shapes the API takes, inline or as `file = "relative/path.toml"`; `RelPath` refuses absolute paths, `..` and anything resolving outside the manifest directory.
- Secrets carry an environment variable name (`ensure_env_name`), never a value; `Resolved::validate` returns unset variables as warnings.
- `load` -> `Loaded::resolve` -> `Resolved::validate`: the file and environment rules live here, everything else (shapes, uniqueness, cross references, the portability gate with `Asset::Local` allowed, `overrides` only on Jobs) is `firemage_wire::ManifestDocument::validate`.
- `Resolved::document()` is the wire `ManifestDocument` (file references dropped, secrets as names); `Resolved::plan()` adds the `Upload`s a client pushes first.
- `Output` and `PolicyEntry` are the wire `ManifestOutput` and `ManifestPolicy` under their schema names.
- `Manifest::add_*`/`remove` back the `firemage manifest` verbs and serialize to stable TOML.
- No database or runtime dependency; `apply` and `export` live in the CLI.
