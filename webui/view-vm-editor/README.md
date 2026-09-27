# view-vm-editor

Shared full-page Create and Edit VM form with collapsible sections and a section index.

- Hosted at `#vms/new` and `#vms/{id}/edit`; one submit saves the complete definition. The Machine section summary reads `Job · Managed · Jailed` (`Socket · External` for an attached socket).
- Guided setup covers machine (name, capacity, Persistent or Job type, runtime), storage, OCI command override, network, egress, environment, attachments, boot inputs, limits, metadata and terminal.
- Existing egress, environment, boot and security editors can apply changes to the draft without an API write.
- Kernel search uses the catalog; file and secret attachments retain identities, destinations and permissions.
- Full TOML round trips preserve every section. Runtime socket and isolation are fixed when a VM is created.
- The server validates ownership, policy and prepared disk constraints before saving.

- Egress selects a shared policy. Creating one opens a full page while the VM draft remains mounted.
- The Network section carries a Monitoring radio (Off / Metadata / Metadata + pcap) once a network is selected; the spec only carries `monitoring` when it is on.
- New VMs default to OCI. Terminal separates raw serial input from optional Web Terminal and its shell argv.
