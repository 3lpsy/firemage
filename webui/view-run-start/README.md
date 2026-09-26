# view-run-start

"Start with overrides" dialog for Job VMs.

- Sub tabs (`.sub-tab-bar`) in order: Userdata, Environment (rows with plain or secret values), Resources (vCPUs, memory), Command (managed OCI only), Metadata and Network (networked VMs only). Network is a VM setting / Off / Metadata / Metadata + pcap radio; the draft starts at the VM setting and sends `monitoring` only when it differs from the VM.
- Userdata uses the shared `ShellEditor` from `component-controls` for shell highlighting; Command and Metadata are JSON textareas.
- Fields are prefilled from the VM definition; only tabs that differ are sent as `overrides` on `{"action":"start"}`, so an untouched dialog starts a plain run.
- `Draft::build` names the tab of a rejected field; the dialog switches to it and marks its tab button until the next submit.
- Environment overrides merge over the VM environment: matching names win, other variables are inherited. The server validates the merged spec.
- The pure `Draft`/`Baseline` builder is unit tested; the recorded overrides appear on the run in History.
