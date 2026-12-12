# Firemage 0.46.0

- Server tracing covers the whole server. Every request, database statement and unit of work is a span: VM actions and edits, image and asset fetches, mounts, service maps, hardware, shells, updates and the background workers, plus a span per call to OIDC, registries, downloads, Git, object storage, Vault, instance metadata, the release server, egress upstreams, Firecracker and the guest agent. Each outbound call logs one closing line with the destination's host, status and attempts; a call whose error can name a URL, a path, an object key or a token gives a fixed reason instead of the error. Only a peer on loopback can continue its own `traceparent`. Lines inside a request or unit carry `trace_id`. See docs/TRACING.md.
- Each `[server.telemetry.tracing]` key can be set alone with `FIREMAGE_TRACING_*` or `--tracing-*`, laid over the table. The server logs at start whether tracing is on.
- New server keys `log_slow_query_ms` (default 200) and `log_slow_outbound_ms` (default 30000), also `FIREMAGE_LOG_SLOW_QUERY_MS` and `FIREMAGE_LOG_SLOW_OUTBOUND_MS`, set when a database statement or an outbound call logs a slow warning; 0 turns it off.
- A trace export after an idle period no longer fails on a pooled connection the collector closed.

# Firemage 0.45.0

- API tokens take a scope. `apitoken create --scope provision` (`"scope": "provision"` on `POST /v1/apitokens`) makes a key that reaches only manifests, secrets, identities, the asset and kernel lists, host updates, host config and API tokens; every other route answers 403. A key cannot mint a wider scope than its own. Existing keys and sessions are `full`. Token creation now also returns the new key's `id` and `scope`, and listings show `scope`.
- `POST /v1/manifests/bundle/plan` and `/bundle/apply` take a manifest directory as JSON files with its `${VAR}` values. The server renders it without reading its own environment, plans the changes without writing anything (VM changes a running VM would defer are listed apart as pending), and applies it, storing changed file-backed assets and kernels itself. Secret values never travel in a bundle.
- `POST /v1/apitokens/rotate` lets an API token replace itself with a new token of the same name, scope and lifetime; the old token stops working at once. Provision tokens may call it, so automation can renew its own credential. `GET /v1/apitokens` marks the calling token `current`.
- `PUT /v1/users/{id}` accepts `clear_password` (`user update --clear-password`), which removes a password from an account that keeps another way to sign in.
- `PUT /v1/config` and `/v1/config/validate` accept `keep_host_managed`, which keeps every Locked field and the client table from the current file, so a caller can declare only the editable fields.
- A manifest's unset `${VAR}` error now says "unset variable" rather than "unset environment variable".

# Firemage 0.44.0

- A VM's Serial tab is now Logs, with VM Logs beside Serial Output. VM Logs shows the VM's own events across its lifecycle and the services around it: boot, stop, root disk and volumes, mounts, network and egress, config updates, the guest agent and shells, service maps, hardware, credentials and API requests. It filters by source, minimum level (Error by default), text and date, sorts either way, follows new lines until you scroll up, exports NDJSON and works for stopped VMs. Each VM keeps up to 128 MB in 16 MB segments, oldest dropped first; the log is deleted with the VM. An administrator can clear it, and the clear is recorded. New routes: `GET /v1/vms/{id}/vm-logs`, `/summary`, `/export`, `/stream` (server-sent events) and `POST /v1/vms/{id}/vm-logs/clear`.

- A VM's Credentials tab no longer reports "VM not found" for an existing VM. Credentials stay with their owner, so an administrator viewing another owner's VM sees a plain explanation, and `GET` or `PUT /v1/vms/{id}/identities` returns 403 instead of 404. A missing VM is still 404. A granted credential on a stopped VM says it starts when the VM boots.
- The Files view and guest file downloads work on hosts with many CPUs. debugfs loaded the disk's allocation bitmaps with a thread per CPU, which passed the extraction sandbox's 512 MiB address-space limit and failed every read with `debugfs stat <2>`. Guest disk reads now open the filesystem without its bitmaps (`debugfs -c`), which no read needs.
- A failed guest disk read names debugfs's diagnostic in the API error and the request log, with control characters escaped and at most 512 characters, instead of only the command. A disk debugfs rejects answers 502; a reader that cannot start or dies stays a 500 that names its exit status.
- When an operator turns RUM on, browser errors carry what identifies the bug: the real message and stack, the failed request's method, path, status and server body, and the Rust event's fields. Only credentials, authentication session ids and GPS coordinates are redacted, in place; an error whose causes hold one is re-emitted redacted rather than dropped. API rejections report except 401 and 403. Unmarked clicks are named by their redacted text, and inputs stay masked. The loader is the shared RUM contract v3, which Firemage extends only to accept `/v1/` route templates.
- Concurrent CLI logins no longer fail when another login removes its pending profile marker while this one resolves the path.

# Firemage 0.43.1

- The hardware guest kernel is the 6.12.111 build stored under `binaries/firemage/kernels/6.12.111-firemage-hardware-c3f24b900ba9/`, made by `kernel.yml` with the current recipe, profile and toolchain. It replaces the earlier 6.12.111 build `6542c645736f` that past releases republished.

# Firemage 0.43.0

- API errors carry the status of the failure: 400 for request data, 401 for expired or revoked authentication, 403 for permission and host policy refusals, 404 for missing resources, 409 for state conflicts, 429 for rate limits, 502 when the VMM, a guest, a registry, a Git remote or the OIDC provider fails, and 503 when a host resource is busy. Anything unplanned is now a 500, not a 400, and logs at error; refused changes log at info.
- A login, OIDC exchange or API token request whose password, account or parent token was revoked while it ran no longer issues a credential.
- Resolved secrets are a redacted type, so formatting one never prints its value.
- A VM create or edit that is refused or deferred no longer leaves its inline egress policy behind.
- An explicit kernel reimport with new bytes replaces them under the same name and alias.
- Direct mode holds the data directory lock while disposing and removes the directory only after moving it aside, so a new engine never starts in a directory being deleted.
- Persistent VM volumes can grow: raise `size_mib` on a stopped VM and restart, and the host extends the disk and the guest grows the mounted ext4 online. Volumes never shrink, the per-volume limit is now 2 TiB, and the VM form keeps a volume's saved size as its minimum.
- `vm import --replace --rebuild`, `manifest apply --rebuild` and `direct apply --rebuild` rebuild the root disk of an existing Persistent VM whose document names a different root image, keeping its volumes. Without the flag such a change is still refused. `ManifestApply` and `VmConfigImport` gain an optional `rebuild` field.
- Networks report how many VMs use them, and network traffic rows show each Job's latest run and monitoring level. This adds a field to the network API, so a CLI older than 0.43.0 cannot list networks from this server; update both together.
- The policy inspector shows HTTP rules' client labels and host rewrites. Hardware, Snapshots, grant, network and credential provider screens use the shared catalog and form layouts, and every TOML, JSON and command input uses the shared code editor.

# Firemage 0.42.4

- Updating the registry username or secret reference for a persistent VM keeps its root disk. Running guests pick up the new spec without a restart.

# Firemage 0.42.3

- Direct CI examples fetch their model and upstream proxy credentials from Vault using the dispatched job identity.
- Firemage now opens existing SQLite databases with SeaORM 2 and retains their migration history.
- The guest reports malformed persisted mount records as I/O errors. The CLI, HTTP handlers, guest session and runtime credential code build in smaller crates.

# Firemage 0.42.2

- No behaviour change. The agent instructions and CI notes describe the pull request flow: a change lands by pull request, and a release is the operator's merge of `master` into `release`.

# Firemage 0.42.1

- The generated OCI init, when it runs outside PID 1, now stops its workload when a stop signal arrives while the workload is being started. Before, a signal in that instant found no workload to stop and left it running after init exited. Guests, where init is PID 1, were not affected.
- Builds read the shared `DEPENDENCY_INDEX`; `FIREMAGE_DEPENDENCY_INDEX` is no longer read. Every `just cargo-*` recipe first checks that the index answers and keeps crate downloads on its own origin, and development builds use `sccache` when it is installed. The CLI package is now `firemage-cli` (`cargo build -p firemage-cli`); the binary is still `firemage`.
- No other behaviour change. The guest helper's network setup and the server's shared extractors and asset, kernel and snapshot handlers build as their own crates, the last inline test modules moved to `tests.rs` files, and no module is included with `#[path]`.

# Firemage 0.42.0

- Asset and kernel uploads stream. The Web UI sends the chosen file without reading it into the tab's memory, and the server writes it to a temporary file in the catalog directory as it arrives, answering 413 as soon as a declared or received size passes the limit. VM starts, VM edits and other asset changes no longer wait while an upload arrives: the catalog lock is held only to publish it.
- Synchronized directories re-hash only the files inotify reports, and every other link to a reported file, instead of the whole tree every 30 s. A full re-hash still runs every `server.mount_policy.audit_interval_seconds` (300 by default, 30 to 86400) and after a lost event, to catch writes inotify cannot see. Guests take the interval when their VM boots.
- New `database_journal` server setting, `delete` by default. With `wal`, request and shell authentication, VM lists and VM reads use four read-only database connections and no longer wait behind a write, such as a commit stalled on a busy disk during a guest build. Restart to change it; the database then keeps `-wal` and `-shm` files beside it.

# Firemage 0.41.1

- No behaviour change. The workspace denies unsafe code outside the modules that call the kernel or libc, every dependency comes from the workspace manifest, and tests live in each module's `tests.rs`. CI pins forge-ci 0.8.46; the RUM loader's tests are their own `test-rum` gate, the empty doctest gate is gone, and `just cargo-test-e2e` is now `just cargo-e2e`.

# Firemage 0.41.0

- No behaviour change. The runtime's network monitor, file asset catalog, hardware broker, service-map sessions, catalog publication journal and process checks now build as their own `firemage-runtime-*` crates, so a change to one recompiles and tests less of the server.

# Firemage 0.40.0

- Browsers sign in once more after this update. On an HTTPS `public_url` the session and OIDC cookies are now `__Host-firemage_session` and `__Host-firemage_oidc`, which a sibling host cannot set.
- Logins are budgeted per remote address: one address may spend 30 of the server's 300 login requests a minute, so one client's flood no longer locks everyone out. Clients behind one reverse proxy on another host share their proxy's 30; a proxy on loopback or the Unix socket shares only the 300, so rate-limit per client there. Without OIDC configured, the OIDC routes refuse before charging the budget.
- When a browser session expires, a sign-in dialog opens over the page instead of replacing it, so an unsaved edit survives and Save can be retried. The same user signing back in keeps the page; another user starts fresh.
- A browser session now slides: it ends after `session_ttl` (24 h by default) without a change made in the UI, instead of 24 h after sign-in, and never later than the new `session_max_lifetime` (30 days by default, restart to change). Page polling does not count as activity. Revoking a session or disabling its user still ends it at once, and the session cookie now lasts to that deadline. CLI sessions and API tokens are unchanged, except that a CLI refresh of a browser session obeys its deadline. Migration `m049_session_renewal` adds the deadline column; sessions signed in before the update keep their fixed expiry.
- API and CLI logins, the first serial console input of each session, and the secret sources, credential providers, mounts and service maps a manifest applies now appear in the activity log. The activity log is indexed (migration `m048_activity_indexes`), and each login deletes expired sessions and API tokens.
- `manifest apply` has the server check the manifest (`POST /v1/manifests/preflight`, administrators only) before it writes any secret or upload, so a bad reference changes nothing. Upgrade servers before or with CLIs: an older server answers that check with 404. Overlapping applies by one owner now run one at a time and can no longer create two VMs with one name.
- Serial logs keep only the newest `serial_max_segments` rotated segments per run or VM (default 8, 1-1024), so guest console output can no longer fill the data directory. `vm logs --full` starts at the oldest segment kept.
- A busy routing lock, a failed `ip` or `nft` check, or a host-only target missing from the host no longer fences a VM's network until a manual Refresh. The first two are tolerated like a slow VMM, every such fence reopens once the host check passes, and a busy lock alone never stops the VMM. A mismatched NIC, TAP, MAC or route still fences at once until Refresh.
- A VM in `unknown`, whose VMM answers no probe, no longer keeps an unverified network for as long as that lasts. After the grace an unanswered NIC query gets (about 40 s from the first missed probe), its network is fenced; the VMM keeps running, and access reopens by itself once the VMM answers again.
- One VM's failed recovery no longer keeps the server from starting. Hardware VMs keep a self-healing fence across restarts, a repaired network resumes its monitoring capture, and an incomplete catalog update delays only its own VMs' self-heal.
- SOCKS5 refuses a domain with a trailing dot, which used to slip past host deny rules.
- Asset downloads stream from disk instead of loading the whole file, and no longer hold up VM starts and edits. Git asset imports expand under the data directory instead of the system temp directory, and keep dangling symlinks inside the checkout.
- Remote mount sources re-check their authorization once a second instead of on every 64 KiB frame; revocation still stops writes within a second. A mount with more directories than inotify can watch no longer re-hashes its tree every second.
- A Web Shell paste over 4 MiB is refused with a notice and keeps the shell open.
- Web UI files carry ETags, so reloading an unchanged UI answers 304 without the bundle. The VM Network tab refreshes its summary every 10 s instead of every 2 s.
- Update status answers while an update check runs. Accepting an update ends streaming exports with an error instead of a complete-looking file, and a completed update removes the recovery copies of earlier ones.
- An OIDC-linked user can be edited, Disable included, after OIDC is unconfigured.
- Periodic refresh no longer repeats the stop cleanup of settled stopped VMs, and Refresh skips a redundant network check.

# Firemage 0.39.3

- A running VM no longer flips to `unknown`, dropping its web shells and credential workers, when one Firecracker state probe is slow. It takes three failed probes over at least 8 seconds, and each failure is logged.
- A VMM that is slow to answer the network check no longer cuts the VM's network until a manual Refresh. The check is retried, tolerated for two passes, and a fence caused only by a missing answer reopens once the VMM answers. A mismatch still fences at once until Refresh.
- In the Web Shell and Serial TTY, Ctrl+C with a selection copies it instead of interrupting the guest, like Ctrl+Shift+C and Ctrl+Insert. The copy drops the selection, so the next Ctrl+C interrupts. Option+drag selects on macOS while a program has mouse reporting on.

# Firemage 0.39.2

- A Persistent VM whose image keeps `/run` on the root disk no longer logs `mount run was not adopted or was replaced` every 5 seconds after a restart. The guest discards a final flush request left by an earlier boot.
- A release is the operator's merge of `master` into the `release` branch; the release run creates the tag itself, and a tag push no longer starts a release.

# Firemage 0.39.1

- The egress proxy forwards an escaped slash (`%2F`) between two plain path segments, so scoped npm packages (`/@scope%2Fname`) install through it. The parts it separates must not be empty, `.` or `..`, and deny rules also match the decoded path.
- The default transfer rate for a mount and the host ceiling rise from 16 MiB/s to 64 MiB/s. Saved mounts keep their stored rate; change one with `mount update` or by reapplying its manifest.

# Firemage 0.39.0

- VMs take an optional one-line description (`vm create --description`, the VM form, manifests and the API). The VMs table shows it in a DESCRIPTION column and the VM page after its meta line; editing it applies to a running VM.
- Add and delete named web shell sessions on a VM without changing its definition, from the Web Shell's `+` (start from an existing session, then adjust arguments, working directory and user) or `vm session add` and `vm session delete`. Added sessions survive reloads and daemon restarts, count against `max_sessions` and are deleted with the VM; deleting one kills it first. Sessions, configured ones included, can set a working directory, which needs the current guest helper: restart a VM running an older one.

# Firemage 0.38.0

- Releases come from forge-ci: one candidate is built and gated on `master`, and the tag publishes it with a Transit-signed `update.json` that hosts verify before installing; the legacy release workflows are gone.
- A Rust acceptance harness boots real Firecracker VMs in a nested-KVM guest on every `master` run (CLI, lifecycle, networking, mounts, snapshots, credentials), replacing the Python test suites; the sync benchmark is Rust too (`bench/`).

# Firemage 0.37.0

- Add named-profile CLI host update status, exact-version check and install commands. Signed selection uses the managed release template, keeps the existing host/VM guards, and verifies reconnecting status and health without retrying an uncertain install.

# Firemage 0.36.0

- Update OCI images from Storage → Root Disk. Persistent rebuilds confirm root data loss and can start afterwards; Job base refreshes repull the same tag or select another image while keeping run history. Failed pulls keep the previous disk, and progress remains available after closing the dialog.
- Restart a managed OCI Persistent VM from the guest-helper guidance to load the host's current helper while keeping its root disk. The restart waits for guest exit; Force Stop cancels the pending start.
- Opt-in server tracing exports bounded, redacted request and selected operation spans over HTTPS. Existing JSON logs gain trace IDs for correlation. Settings stay host-managed and disabled by default; CLI and worker modes do not start an exporter.
- Browser RUM uses the UI's logging, error and panic hooks with static error categories. Authentication transitions stop collection before requests begin, and stale session responses cannot restore the old identity. Session replay stays disabled.

# Firemage 0.35.0

- Keep named server profiles in one client configuration. `login -s NAME --url URL` saves each server with its own session, and `-s NAME` or `FIREMAGE_SERVER` selects it. `profile list`, `show`, `default`, `rename` and `remove` manage them. Existing single-server files keep working; explicit selections reject connection and credential variables that could select another server.
- `apitoken create NAME --expires-at UNIX_SECONDS --save` saves the generated API key directly in the selected profile's private `config.toml`, without printing it. It preserves other profiles and the default, and stops using that profile's previous session. Existing API-key ownership and expiration limits still apply.
- Refresh commands save rotated sessions, logout removes only the session it revoked, and expired sessions are refused locally. Concurrent CLI writes and process interruptions fail closed instead of pairing a new session with another server's settings. A fresh login repairs an interrupted save.

# Firemage 0.34.0

- Optional browser RUM: `[server.rum]` (or `FIREMAGE_RUM`) sends web UI page views, errors, failed or slow requests and clicks from signed-in pages to OpenObserve. It is off by default, host-managed and restart-only. The page loads the pinned OpenObserve SDK from its own origin and drops query strings, page text and every identity but the user's ID before anything leaves it. A configured `site` joins the CSP's `connect-src`; otherwise the policy is unchanged. See `docs/RUM.md`.
- Searching or paging the Assets page asks the server to rescan the asset roots only once per refresh. Each keystroke used to queue another serialized rescan, so a search could stay on "Loading assets…" for many seconds.
- Releases are signed with a new key, which this release embeds. 0.33.4 and older verify updates only against the previous key, so their updater refuses this release: install it once by hand, or set `server.updater.public_key` to the key in `crates/update/release-public-key.pem` (fingerprint `SHA256:1Vsx4y+ynbgpd8fBEPFul4CA1UktlDUzFsbnQrZUEPo=`) and restart first. Later releases update as before.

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
