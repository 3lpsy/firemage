Offline schema for `firemage direct apply` manifests: kernels, assets, networks, upstream proxies, egress policies, secrets and VMs in one TOML.

- Every section holds the same shapes the API takes, inline or as `file = "relative/path.toml"`; `RelPath` refuses absolute paths, `..` and anything resolving outside the manifest directory.
- Secrets carry an environment variable name (`ensure_env_name`), never a value; `Resolved::validate` returns unset variables as warnings.
- `load` -> `Loaded::resolve` -> `Resolved::validate`: shapes, uniqueness, cross references (kernel/asset/policy aliases, network names, proxy aliases, every referenced secret), the portability gate with `Asset::Local` allowed, and `overrides` only on Jobs.
- `Manifest::add_*`/`remove` back the `firemage manifest` verbs and serialize to stable TOML.
- No database or runtime dependency; `apply` and `export` live in the CLI.
