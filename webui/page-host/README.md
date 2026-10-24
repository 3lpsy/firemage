# page-host

Host status page at `#host`, hosted by the authenticated app shell.

- Reads CPU and memory capacity, KVM availability, server uptime and resource counts from `/v1/host`.
- Refresh reloads the summary; this page has no mutation controls.
- Host readiness does not imply that a particular guest image can boot.
