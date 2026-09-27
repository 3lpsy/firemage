# view-vm-detail

VM sidebar and full page with configuration transfer, attachments, lifecycle controls, host security, egress, environment, boot inputs, guest serial, terminal access, Firecracker diagnostics, output files, metadata, and raw Firecracker access.

- `view` crate in the desktop web UI.
- Full pages use `#vms/{id}/{tab}` with browser history; inventory sidebar tabs stay local.
- Overview groups Resources, Isolation and Configuration; Advanced groups Metadata, Firecracker Logs and Firecracker API. Grouped tabs render a shared `.sub-tab-bar` under the top row, the same bar Serial uses for its streams.
- Tab headings keep a 12px gap to their content; tables and key-value lists use the theme density. The side panel wraps its tab row instead of scrolling it.
- Start prepares automatically; manual Launch appears only for eligible VM definitions.
- Web Shell opens a separate guest PTY; Serial keeps log output and raw TTY Stream independent.
- The full-page header is a title row (name, state, type badge), one `.vm-meta` line (ID, a Job's run segment, then labeled values: vCPUs, memory, network, guest IP, isolation), the lifecycle row and the tabs. The side panel keeps its stacked layout.
- Jobs get Start with overrides, a History tab instead of Snapshots, and run-scoped Files, Serial and Firecracker logs at `#vms/{id}/runs/{run}/{tab}`. An older run's page replaces the lifecycle row with Back to latest run and Delete run on the title row; Delete run confirms, posts the run delete route and opens the same tab on the unscoped route. The latest run is the live VM and keeps the full header.
