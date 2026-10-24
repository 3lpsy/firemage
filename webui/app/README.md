# app

Desktop WASM entry point, sidebar shell, profile menu, and purple visual system.

- `app` crate in the desktop web UI.
- Plain Cargo plus wasm-bindgen; assets load from the same origin.
- Mounts, Services and optional Hardware have sidebar catalogs; credential providers live in Secrets.
- The top bar profile menu shows the signed-in username and opens Users, API tokens, Activity, Configuration and Sign out; administrator-only entries stay hidden for members.
- Session changes replace the authenticated page tree, dropping drafts, pending tasks, and shell resources.
- `#vms/{id}/shell[/{session}]` renders the full-screen Web Shell alone, without the sidebar or top bar.
- Desktop layout targets 1280–1920 px.
- `assets/theme.css` owns the shared tokens (controls, tables, key-value lists, headings, dialogs); crate style sheets add only component-specific rules and never restate table or field spacing.
