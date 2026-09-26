Boot input view in the VM inspector’s Boot tab.

- Uploads or pastes boot file contents as text or base64 copies, never host shares.
- Configures guest destinations with inline removal; UID/GID and octal permissions share one row.
- Edits the userdata script run after guest setup with the shared shell-highlighted textarea.
- Preserves other VM definition fields and requires a stopped VM.
- Library assets share the create/edit VM attachment picker and preserve stable asset references.

Below the inputs, a read-only "Resolved Firecracker configuration" block loads
`GET /v1/vms/{id}/launch-plan`: the launch command line, the numbered API
requests as pretty JSON in one mono scroll box, and the seed manifest with
sources named by reference. A refresh icon reloads it; copy takes the text.

Saved userdata and its editor share shell highlighting. Each has a copy action
beside its heading; the editor copies the current unsaved text.
