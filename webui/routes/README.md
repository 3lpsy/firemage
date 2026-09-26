# routes

Navigation names and administrator-only page classification.

- `routes` crate in the desktop web UI.
- Shared by the authenticated app shell and its resource pages.

- Full VM tabs use `#vms/{id}/{tab}`; bare VM URLs still open Overview. Drawer tabs remain local.
- `VmTab` nests `OverviewTab`, `NetworkTab` and `AdvancedTab`; grouped slugs are `overview/isolation`, `network/proxy`, `advanced/metadata` and so on. A bare `network` opens Flows. Former top-level slugs parse to their grouped tab and `ensure_canonical_vm_tab` rewrites the URL in place.
- `history` lists a Job's runs; `VmTab::is_shown_for` hides it for Persistent VMs and Snapshots for Jobs. `#vms/{id}/runs/{run}/{tab}` scopes a tab to one run (`VmPath::Detail.run`, `vm_tab_path`).
- VM creation/edit, snapshot inspectors, and egress catalog/policy editor paths use URL fragments.
