# component-volumes

VM-private volume rows for the VM form and the VM page's Storage → Volumes view.

- `VolumeFields` is the form's Volumes section, with a name, guest directory and size in MiB per row, up to `MAX_VOLUMES` rows. For an existing VM it reads `GET /v1/vms/{id}/volumes`. A row loaded with a disk keeps its name and size and cannot be removed; a new row with the same name stays editable and fails validation. The refresh icon re-reads the disks after a delete in another tab.
- `VolumeForm`, `volumes` and `apply` convert rows, prefix row errors with "Volume n:", then run `firemage_wire::validate_volumes`, the rules `VmSpec::validate` applies. The editor's full validation adds the spec-level rules for the VM kind, guest helper, drive ids and mounts. No rows removes `volumes` from the spec.
- `Volumes` lists each volume with its size and host allocation, or "Created on next start". Administrators delete a disk behind a confirmation while `is_vm_stopped` holds, and Edit volumes opens the VM form. Jobs see a note instead.
- The runtime enforces the edit and delete rules; the UI only mirrors them.
