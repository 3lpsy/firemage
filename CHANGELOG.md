# Firemage 0.33.4

- `manifest apply` converges VMs that are running, paused or prepared. An unchanged VM reports `unchanged` and is not rewritten. A change the VM's state allows applies live; a change that needs a restart is reported `pending` with its fields and reason, leaves that VM as it was and is never started, while the rest of the manifest applies.
- A 0.33.3 or older CLI cannot read a `manifest apply` response that reports a VM `pending`, and fails after the server has applied the rest of the manifest. Upgrade CLIs with or before their servers.
- A manifest server trust that differs from the stored one only in its connection updates the trust in place. Host, port, mode, key material and fingerprints must still match.
- DNS delegation grants refuse uppercase owner and proxy IDs, which never matched. The update preflight refuses such a configuration and prints why.
- A remote mount source whose session failed without a transport interruption reconnects instead of staying attached and unusable.

# Firemage 0.33.3

- Host DNS and SOCKS UDP relay grants can name their owner by `owner_username` and their proxy by `proxy_alias`. Names match exactly and resolve at each use, so a grant applies once the proxy exists without a restart. Renaming a proxy updates its running VMs' egress.
- A failed Git asset fetch names its cause, such as a pack validation reason, a proxy's CONNECT status or a connection class, and logs it with the libgit2 error class. Text the Git server sent stays out of responses and logs.
- The update preflight prints the reason it refuses a configuration.
- A remote mount whose source request was canceled mid-transfer reconnects instead of retrying the dead session forever.

# Firemage 0.33.2

- Accept Git packs whose last object inflates past one pass instead of failing the fetch as truncated.
- Compute the SSH probe's Diffie-Hellman secret at its exact length, so one key exchange in 256 no longer fails host verification.

# Firemage 0.33.1

- Preserve OIDC replay protection and credential restrictions across restarts. Correct OAuth client authentication and service credential revocation.
- Recover interrupted VM starts, pauses, and stops. Keep Job run numbers unique after history deletion.
- Make snapshot capture and restore survive cancellation and recovery safely. Reject stale memory snapshots after disk replacement and incompatible root disk sizes.
- Correct mount recovery, deferred completion, metadata and hardlink preservation. Detect content changes with unchanged timestamps and reduce unnecessary scans.
- Fix Git asset overlays at volume roots, long symlink targets, and interrupted asset cleanup.
- Restore firewall filters before reopening network access. Correct guest routing, signed requests, HEAD responses, TLS secret reloads, and service shutdown. Preserve active service connections when saving unchanged settings.
- Prevent cleared network history from returning and avoid recounting history during exports. Preserve manifest receipts after partial failures.
- Fix terminal refresh, Job action recovery, history selection and pagination, credential rotation settings, service lists, and mount filter editing.
