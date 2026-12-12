# view-vm-editor

Shared Create and Edit VM view hosted at `#vms/new` and `#vms/{id}/edit`.

- `component-layout`'s `FormPage` frames the page (breadcrumb, section index, errors, actions bar); `sections.rs` holds the `SectionSpec` consts.

- Guided sections and Full TOML edit one complete definition. Section dialogs and catalog creation retain the draft until the main save.
- Invalid generated TOML can return to the original guided fields. Invalid manual TOML remains available until repaired or explicitly discarded with Use guided draft.
- Existing saves retain the spec's original revision; the server validates ownership, policy and prepared disk constraints.
- Running VMs expose supported live controls. Boot-only sections say Requires restart; mounts explain the synchronization pause, and network selection controls IPv4/IPv6 address fields.
- Catalog-backed kernels, files, secrets, mounts and services preserve their references through TOML. Hardware access opens separately for an existing VM.
- Boot inputs uses `view-boot`'s `UserdataSource` (Inline script or Asset); `userdata_asset` is a merge key, so switching source drops the other field.
- Volumes (`view-volumes`) sit below Mounts and require a restart. For an existing VM, rows whose disk exists keep their name and size and cannot be removed until the disk is deleted from Storage → Volumes.
- Jobs show Keep latest runs (1-1000, blank keeps every run); merging drops it for Persistent VMs.
- New VMs default to managed OCI. Runtime and isolation become fixed after creation; raw serial input and optional shell access have separate controls.
- Shell access also edits the default user and configured sessions (`firemage_webui_component_web_shell::TerminalForm`); guided saves own both and keep session limits set elsewhere.
