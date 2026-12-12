# view-networks

Network inventory and explicit isolated, Firemage-only, host-only, or unrestricted policies.

- `page` crate in the desktop web UI.
- Rendered by the authenticated app shell.
- Mutations use the server session and CSRF token.
- IPv4, IPv6, and Dual stack select which subnet/gateway pairs are saved. Inactive draft fields survive switching; shared wire validation runs before submission.
- Each family suggests its first usable subnet address as the gateway until it is edited.
- Each row expands through the chevron `icon-button` into a traffic panel (`traffic.rs`): a window select (last hour, 24 hours, 7 days) drives `GET /v1/networks/{id}/traffic` for a per-VM table, top destinations and the denied packet count.
- Network names remain editable when attached to VMs; selectors and mutations use stable IDs.
- Name and policy changes apply live; changing families, subnets, or gateways requires detaching VMs. Inventory shows every configured address family.
