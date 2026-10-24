# firemage-guest

Linux guest control, terminal sessions, synchronized mounts and raw USB.

- Managed control uses privileged vsock port 1023, terminal 1022, mounts 1021 and USB 1020. Legacy terminal 1024 and mounts 1025 remain supported. Every listener accepts only host CID 2; host authorization never trusts guest claims.
- `control/` owns the live mount registry, terminal activation and independent configuration generations. Root-only state uses private directories and no-follow traversal.
- `mounts/` pins guest directory descriptors, fences removed bindings and replaced streams, and reports completion only after durable coordinator settlement. Run, generation, epoch and operation tickets reject stale reports.
- `mount_run/` separates boot release from owned suspension/resume. Background is the default; captured Blocking bindings gate userdata. `mount_progress/` serves bounded read-only status independently of data work, with non-root `mounts status` and deadline-bounded `mounts wait` commands.
- `usb/` reserves compatible VHCI ports after their previous USB-core children disappear, consumes expiring handoff tokens once, and scopes detach to an attachment generation. Device permissions belong to the guest image; kernel support is optional.
- `session/registry/` owns named sessions and bounded replay; ephemeral shells share its process cleanup. Disabling terminal access stops both kinds while preserving the main workload.
- `session/overlay.rs` holds the host-pushed hardware variables that new sessions apply over the inherited environment.
- `volumes/` (`--volumes FILE`) finds each volume's virtio disk by its ext4 superblock label, requires exactly one match and mounts it `nodev,nosuid`; it is idempotent and any failure stops the boot.
- `--workload` puts userdata, workload descendants and sessions inside the freezer. Its supervisor stays outside, freezes writers and drains every outbound binding under one 120-second final deadline. A separate warning records unfinished sync without replacing the workload's exit status.
- Managed OCI init bounds optional setup and falls back to an ordinary workload if no requested feature needs the unavailable facility. Production helpers are statically linked.
