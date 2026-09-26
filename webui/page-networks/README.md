# page-networks

Network inventory and explicit isolated, Firemage-only, host-only, or unrestricted policies.

- `page` crate in the desktop web UI.
- Rendered by the authenticated app shell.
- Mutations use the server session and CSRF token.
- New networks suggest the first usable subnet address as their gateway until it is edited.
- Each row expands through the chevron `icon-button` into a traffic panel (`traffic.rs`): a window select (last hour, 24 hours, 7 days) drives `GET /v1/networks/{id}/traffic` for a per-VM table, top destinations and the denied packet count.
- Network names remain editable when attached to VMs; selectors and mutations use stable IDs.
