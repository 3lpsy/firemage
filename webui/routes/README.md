# routes

Navigation names, sidebar and profile menu placement, and administrator-only page classification.

- `routes` crate in the desktop web UI.
- Shared by the authenticated app shell and its resource pages.
- `Page::SIDEBAR` lists sidebar entries; Users, API tokens, Activity and Configuration (`Page::PROFILE`) open from the profile menu. Their `#users`, `#tokens`, `#activity` and `#config` links are unchanged.
- Mounts use `#mounts`, `#mounts/new` and `#mounts/{id}/edit`; readers see their owned and granted mounts.
- Assets use `#assets` and `#assets/{id}` (`use_asset_path`, `navigate_asset`).
- `use_leave_guard(dirty)` holds navigation away from a page with unsaved edits: sidebar and profile menu buttons check `is_leave_allowed`, hash changes from links or Back are undone with `history.replaceState`, and the blocked target goes to the page's confirm, which calls `leave`. It also arms `beforeunload`.
- Secrets use `#secrets/secrets[/{name}]` and `#secrets/providers[/{id}]` (`use_secrets_path`, `navigate_secrets`); the page parses its own tabs.

- Full VM tabs use `#vms/{id}/{tab}`; bare VM URLs still open Overview. Drawer tabs remain local.
- `VmTab` groups Overview, Storage, Egress, Network, Boot and Advanced. Bare groups open their first sub tab: Resources, Attachments, Policy, Flows, Userdata and Metadata. Boot uses `boot/{userdata|configuration|seed-disk|files}`; Egress uses `egress/{policy|proxy|rules|tunnels}`. Former top-level slugs parse to their grouped tab and `ensure_canonical_vm_tab` rewrites the URL in place.
- `history` lists a Job's runs; `VmTab::is_shown_for` hides it for Persistent VMs and Snapshots for Jobs. `#vms/{id}/runs/{run}/{tab}` scopes a tab to one run (`VmPath::Detail.run`, `vm_tab_path`).
- `#vms/{id}/shell[/{session}]` (`VmPath::Shell`) is the full-screen Web Shell, which the app shell renders without its sidebar; `main` names the main process.
- VM creation/edit, snapshot inspectors, and egress catalog/policy editor paths use URL fragments.

Services use `#services`, `#services/new` and `#services/{id}/edit` (`use_service_path`, `navigate_service_editor`); VM and job-run Services tabs use the normal `services` tab slug.
Egress parses `#egress/{policies|proxies}[/new|/{id}[/edit]]` in its own page; policies also have `/{id}/duplicate`.
