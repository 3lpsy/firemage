# view-vm-runs

History tab body for Job VMs: the run table with multi-select bulk delete.

- Polls `GET /v1/vms/{id}/runs` every 5 seconds; rows show number, state, started and finished times, guest exit code, disk size and a NETWORK column (monitoring rows / pcap size, `0 / 0 B` without monitoring). Runs with recorded overrides carry a "View" table link that opens the JSON in a dialog; the cell is otherwise empty.
- Clicking a row opens `#vms/{id}/runs/{run}/serial`, the run-scoped VM page.
- Administrators select finished runs with the checkbox column (select all in the header) and delete them through one confirmation and `POST /v1/vms/{id}/runs/delete`; the per-row delete uses the same dialog.
- Active runs cannot be selected; the empty state explains that the first start creates a run.
