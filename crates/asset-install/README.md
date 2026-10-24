# Asset installation

Installs seeded files and Git checkouts before a guest workload starts.

- `AssetInstallManifest::validate` checks paths, identities, permissions and overlapping destinations. Manifest types are portable; installation requires Linux with `openat2` and `renameat2` support.
- `run_manifest` reads a bounded manifest and uses `/firemage/input` as its seed root. `install` accepts explicit seed and guest roots for native fixtures. The caller authorizes the attachments and runs the guest command as root.
- `FileInstallManifest`, `run_file_manifest` and `install_files` handle direct boot files and secrets with the same confined staging and atomic replacement. The whole manifest is validated before guest mutation. Copies replace destination symlinks and hardlinks without modifying their targets, reject symlink parents, preserve numeric ownership/mode and run every boot without success receipts.
- Git archives contain a standalone checkout with sanitized `.git` metadata. Extraction accepts bounded uncompressed GNU tar files, directories and confined symlinks. Hooks, alternate object stores, hardlinks, special files and dangling links are rejected.
- Attachment permissions are the file baseline. Git executables and directories gain execute/search bits only for classes granted read or write access; explicit execute bits stay set. Mode `0600` therefore produces private `0700` executables and directories. Overlay leaves unrelated paths and their permissions alone.
- Replace exchanges the destination tree with a staged checkout. Overlay preserves unrelated paths and replaces each `.git` directory as a unit. Operations use directory descriptors and refuse symlink traversal or deletion across mount boundaries.
- Install-once receipts live in private guest state under `/var/lib/firemage/asset-installs`. A receipt follows attachment identity and install settings, not cache generation. Callers rotate attachment identity when settings change or an attachment is recreated.

The seed setup mounts volumes, invokes `firemage-guest --install-assets`, then
`firemage-guest --install-files`. Both installers share a private guest lock.
An installation error stops setup before userdata or the workload. Source
authentication and cache fetching belong to the host runtime.
