Boot input views in the VM inspector and full VM page.

- Uploads or pastes boot file contents as text or base64 copies, never host shares.
- Configures guest destinations with inline removal; UID/GID and octal permissions share one row.
- Edits the userdata script run after guest setup with the shared shell-highlighted textarea.
- `UserdataSource` chooses Inline script or Asset; the asset picker lists text candidates up to 4 MiB with a hidden count, then `AssetPreview` shows the file details, Open asset (administrators) and the read-only highlighted text. The VM form's Boot inputs section reuses it; `apply_userdata` writes exactly one of `userdata` and `userdata_asset`.
- Boot groups Userdata, Resolved configuration, Seed Disk and Boot files. Userdata offers a focused highlighted editor and a direct asset editor link; editing only userdata preserves other boot inputs.
- Preserves other VM definition fields and requires a stopped VM.
- Library assets share the create/edit VM attachment picker and preserve stable asset references.

The read-only Resolved configuration and Seed Disk tabs load
`GET /v1/vms/{id}/launch-plan`: the launch command line, the numbered API
requests as separate highlighted JSON blocks, and the seed manifest with
sources named by reference. Launch arguments use shell-safe quoting and
shell highlighting. Refresh and copy retain the launch order.

Saved userdata and its editor share shell highlighting. Each has a copy action
beside its heading; the editor copies the current unsaved text.
