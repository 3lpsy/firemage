# firemage-ui-fixtures

Emits deterministic `uishot` JSON fixture bundles built directly from `firemage-wire`,
`firemage-wire-vm-log`, `firemage-mount-types`, and `firemage-config` DTOs, so local web UI
previews and screenshot captures run against the compiled WASM bundle without starting a server
or database.

## CLI

```text
firemage-ui-fixtures --list              # print scenario names, one per line
firemage-ui-fixtures --scenario <name>   # print one scenario as JSON
firemage-ui-fixtures [--all]             # print the full schema v1 fixture bundle
```

## Scenarios

- `default`: signed-in administrator with running Persistent and stopped Job VMs, runs, networks,
  egress policies/proxies, mounts, service maps, hardware devices, credentials, kernels, assets,
  snapshots, secrets, server configuration, host metrics, activity, tokens, users, and VM detail
  routes.
- `empty`: signed-in administrator with empty inventories and zero host VM counts.
- `signed-out`: unauthenticated browser session (password and OIDC enabled); protected routes
  return `401` and `POST /v1/browser/login` returns `401`.
- `login-expired`: unauthenticated session with `session_expired = true` for the full sign-in
  screen's expired-session notice.
- `session-error`: `/v1/browser/session` returns `503`, rendering the unable-to-connect screen.
- `session-expired`: signed-in session receives `401` on data routes, raising the session-expired
  re-authentication dialog over the mounted shell.
- `member`: signed-in non-administrator member with read-only catalog views and restricted admin
  tabs.
- `update-available`: signed-in administrator with a newer host release available and a recorded
  last-update outcome for the Host update dialogs.
- `vm-stopped`: signed-in administrator with `sandbox-worker` stopped so stopped-VM modals and
  confirmations (disk resize/rebuild, environment, boot, mounts, services, volumes, snapshots, VM
  delete) are enabled.
- `web-shell`: signed-in administrator with Web Shell enabled and configured, added, and exited
  named sessions for embedded and full-screen shell views and session dialogs.
- `edge-states`: signed-in administrator with read-only server configuration and deterministic
  `POST`/`PUT` conflict and error routes (including `body_contains` matching).
- `error`: browser session loads while data endpoints return `503`.

## Callers

- `forge-ci uishot` (`webui/shots.toml`) and local preview tooling (`just cargo-ui-build-preview`).
- Host unit tests verifying every scenario serializes cleanly from real workspace wire types.
