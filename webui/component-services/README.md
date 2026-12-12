# component-services

Shared service map editor, VM attachments and inbound traffic views.

- Used by the Services catalog, VM create/edit and VM Services tabs.
- The editor is a `component-layout` `FormPage` with Listener, Client TLS (TLS listeners only), Routes, Monitoring and Connection limits sections. VM forms open it as a dialog form inside their own form: Enter in an input submits only the dialog.
- Portable `svcmap` types validate listener modes, TLS identities, guest trust and limits before save; the server enforces ownership and host grants. Guest address family defaults to Automatic, with IPv4/IPv6 overrides under Guest connection.
- VM draft attachments retain route identities through guided and TOML editing. Creating a map preserves the open VM draft.
- The VM Services tab edits attachments directly, including after boot, with a capability hint and an explicit connection-close note for removals.
- Monitoring is one map-level opt-in. VM/run history uses scoped endpoints even after routes are detached; export preserves filters.
- Secret controls store names only. Connection details never render raw headers or payloads.
