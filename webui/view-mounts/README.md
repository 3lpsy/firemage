VM mount selection, guest permissions, and live attachment editing.

- `Mounts` is the VM page's Storage → Mounts sub tab; `MountFields` is the VM form section.
- Uses the authenticated mount catalog and atomic VM mount-assignment API.
- Shares typed attachment validation between guided VM creation and detail editing.
- Preserves direction, numeric ownership, modes, allowed xattrs, and the custom init contract through JSON/TOML editing.
- Displays source and shared conflict policy without exposing credentials. Detaching preserves source and guest files.
- Update capabilities control availability; synchronization progress and its workload pause stay visible while saving.
- Polls owner-scoped current-run status every three seconds, discards responses from another VM/spec/lifecycle view, and separates initial completion from live health and next-boot startup choices.
- Shows automatic sync and retry messages, actionable failures, and the last completed sync time without internal revision counters.
