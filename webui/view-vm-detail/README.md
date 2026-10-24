# view-vm-detail

Shared VM detail view hosted by the inventory sidebar and full VM pages.

- Full pages use `#vms/{id}/{tab}` and `#vms/{id}/runs/{run}/{tab}`; sidebar tabs stay local. Overview, Storage, Egress, Network, Boot and Advanced have grouped tabs. Storage holds Attachments, Mounts, `view-volumes` Volumes and Root Disk; Userdata lives under Boot.
- Lifecycle controls prepare automatically on Start. Jobs have run history and start overrides; Persistent VMs have snapshots.
- Live update progress and retry actions stay visible. Mounts explain the synchronization pause; services and Hardware retain run-scoped history.
- Shared views provide boot inputs, environment, disks, network monitoring, egress, isolation, files and configuration import/export.
- Web Shell opens a separate guest PTY; Serial and raw TTY input remain independent.
- Older Job runs replace lifecycle controls with run navigation and deletion. Files and logs use the selected run, while the sidebar follows the latest.
