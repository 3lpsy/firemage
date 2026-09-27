# view-vm-network

Network tab body of the VM page: monitored flows, proxy requests, tunnel sessions and DNS.

- `view` crate rendered by `view-vm-detail` at `#vms/{id}/network[/proxy|tunnels|dns]`; a Job's `run` scopes it like Serial.
- Polls `GET /v1/vms/{id}/network` and `/network/summary` every 2 s while live; the sub tab implies `kind` (`flow,drop`, `http`, `tunnel`, `dns`). Filters, paging and pending requests reset on a run or sub tab change through the component key.
- Strip shows allowed bytes, denied packets, rows against the cap, pcap against its ring and a Capturing dot. The empty state keys on `summary.policy` and shows a titled Rule counters table when present.
- Marker rows (boot, stop, sampling, caps) span the table; proxy rows expand through the `icon-button` chevron to facts and redacted headers.
- Export JSON and Download pcap are plain download links; Clear is administrator-only (like History's delete), confirms, and posts the current run scope. `query.rs`, `markers.rs` and the empty copy are unit tested.
