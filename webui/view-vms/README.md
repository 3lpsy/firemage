# view-vms

VM inventory, selected-machine sidebar, and full detail, Create and Edit pages.

- Hosted by the authenticated shell at `#vms`, `#vms/{id}/{tab}`, `#vms/{id}/runs/{run}/{tab}`, `#vms/new` and `#vms/{id}/edit`.
- The inventory table has a TYPE column (Persistent or Job) and a type filter; run-scoped pages add the run to the breadcrumb.
- Create and Edit share one form; saving opens the VM detail page.
- Administrators edit stable VMs; supported settings apply live and boot-only settings require stopping the VM.
- Import resolves portable config references before creating a definition.
- Mutations use the server session and CSRF token.
