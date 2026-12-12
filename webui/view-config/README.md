# view-config

Administrator server configuration page at `#config`, hosted by the app shell.

- Validates TOML and previews changes before a revision-checked save with session CSRF protection.
- The TOML editor, the review dialog and the effective settings (`effective.rs`) use the shared highlighted code components.
- Shows effective settings, command-line/environment overrides and pending restart changes.
- Host-only settings remain deployment-owned; redacted placeholders preserve stored credentials.
- Reload confirms discarding unsaved changes. Saving does not restart the server or interrupt running VMs.
