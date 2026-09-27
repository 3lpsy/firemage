Axum HTTP and Unix-socket API with embedded browser UI serving.

- Startup, the data-directory lock and the refresh loop come from `firemage-engine`; handlers are thin envelopes over runtime calls (network CRUD, egress status, catalog views, attachments, logs and raw Firecracker requests live in the runtime).

- Authenticates bearer credentials and browser sessions; browser mutations require same-origin CSRF protection. Password login, the OIDC exchange and OIDC discovery share one 30-per-minute budget (429 beyond it).
- Routes VM lifecycle, catalogs, snapshots, guest files, serial output and terminal input through the runtime.
- `POST /v1/manifests/apply` (administrator) takes a resolved `ManifestDocument` plus `start` names, runs `firemage-manifest-apply` preflight and apply for the caller's own library, and answers with per-section `created|updated|unchanged` results; a failure body adds `applied` and `failed: {section, key}`. Unknown keys (a `file` reference) are 400, missing references 404. Activity is recorded best-effort once the outcome is settled, since VMs may already be running.
- `/v1/vms/{id}/runs` lists a Job's runs; `/runs/{run}` reads or deletes one and `POST /runs/delete` removes many (deletes require an administrator and finished runs). `run=` on logs, directory, files and download selects a run; `{"action":"start","overrides":{...}}` starts a Job with per-run overrides.
- `/v1/egress/policies` and `/v1/egress/proxies` provide catalog CRUD, revisions and associated VMs; mutations require an administrator.
- `/v1/vms/{id}/egress-policy` changes policy assignments, including running VMs; references must belong to the VM owner.
- Migrates legacy egress catalogs before recovering active networking at startup.
- Web Shell uses administrator browser sessions, CSRF-protected single-use tickets and bounded WebSocket relays; credential or VM lifecycle changes close active shells.
- `/v1/vms/{id}/network` (list, `summary`, `export`, `pcap`) read a VM's monitoring rows for its owner or an administrator; `POST .../network/clear` (recorded, 409 on a live scope) and `POST /v1/network-events/clear` are administrator-only; `/v1/networks/{name}/traffic` aggregates the caller's VMs.
