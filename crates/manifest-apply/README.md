Server-side executor for `POST /v1/manifests/apply`: preflight plus ordered upserts of a `ManifestDocument` over the runtime for one owner.

- `preflight(runtime, owner, document)` is read-only: declared secrets, alias-only assets and kernels must exist (`NotFound`), kernel aliases must be free, policy upstream aliases resolve in the document or the owner's catalog, network names must not belong to another account, VM names must be unique and idle (each refreshed under its VM lock). Start names are checked by `ManifestApply::validate` in wire.
- `apply(runtime, owner, document, start)` runs kernels, assets, networks, upstream proxies, egress policies, VMs, then starts the named VMs in order; the first failure returns `ApplyError { source, applied, failed: {section, key} }` with nothing rolled back. Re-posting converges: identical resources report `unchanged`, VMs are replaced through the edit rules and keep id, address and runs.
- Every lookup is owner-scoped (`Some(owner)`); kernels are global; the only cross-account read is the network name check.
- No axum, no secret values: the client pushes secrets and file uploads before posting.
