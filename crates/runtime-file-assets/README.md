# firemage-runtime-file-assets

The owner-scoped file asset catalog: uploads, URL and Git imports, source refreshes, text edits,
aliases and the files a VM's attachments and userdata seed into the guest.

- `FileAssets` is a borrowed view over a `FileAssetsHost` (the runtime). `Runtime::assets()`
  hands one out; the server, CLI and manifest apply reach the catalog through it.
- `FileAssetsHost` is `Core + Vms + Resources` from `firemage-runtime-host`, blanket implemented
  for every `Clone` host. Mutations run as detached tasks that keep an operation admission, so
  a disconnected caller never leaves a half-published file.
- Bytes land through `firemage-runtime-catalog`'s publication journal under the `file-assets`
  lock. A remote source is fetched with the runtime's resource client, which rechecks the
  owner, proxy and secrets until the body is consumed; Git host keys follow the source's policy
  (known hosts, trust on first use or ignore).
- A refresh during a VM's live update stops when the update is cancelled.
- `FileAssetDownload` streams verified content without holding the catalog lock.

Tests run against `firemage-runtime-test-support`'s `TestHost`. Tests that need the runtime's
resource client, secrets, VM definitions or seed stay in the runtime; the `source-fixture`
feature exposes `fixture::{Fetched, Trust, Content}`, `FileAssets::fetch_staged` and
`FileAssets::swap_staged` to them.
