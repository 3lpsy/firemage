Shared stopped-VM Files view for the VM sidebar and full page.

- Browses the root disk through inode-based directory requests; expanded folders load on demand.
- Shows breadcrumbs, ownership, modes and escaped control characters in filenames. Names stay on one line and clip with an ellipsis; the cell title carries the full name.
- Downloads bounded regular files directly with same-origin authentication; symlinks and special files are not downloadable.
- Collapses the directory tree behind a button in narrow containers. Active VMs do not mount the browser.
- For a Job the browser binds to one run (`run` and `run_state` props) and opens once that run has finished; downloads carry the run selector.
