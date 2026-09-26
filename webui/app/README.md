# app

Desktop WASM entry point, sidebar shell, and purple visual system.

- `app` crate in the desktop web UI.
- Plain Cargo plus wasm-bindgen; assets load from the same origin.
- Desktop layout targets 1280–1920 px.
- `assets/theme.css` owns the shared tokens (controls, tables, key-value lists, headings, dialogs); crate style sheets add only component-specific rules and never restate table or field spacing.
