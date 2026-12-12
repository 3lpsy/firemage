# Browser RUM

The web UI can send real-user monitoring (RUM) to an [OpenObserve](https://openobserve.ai) organization: page views,
errors, failed or slow requests and clicks. RUM is off unless the server's configuration turns it on. No build, image
or default config carries a setting that does.

## Settings

`[server.rum]` in the configuration file, or the same table as TOML in `FIREMAGE_RUM` (`--rum`), like `[server.updater]`
([CONFIG.md](CONFIG.md)). The table is host-managed: the API and the settings page cannot change it. Changes require a
restart. A malformed value is refused with the key named, and an unknown key in the table is an error.

| Key | Default | Rule |
|---|---|---|
| `enabled` | `false` | every key below is ignored while false |
| `organization` | none, required when enabled | 1-64 of `A-Z a-z 0-9 _ -` |
| `client_token` | none, required when enabled | 1-128 of `A-Z a-z 0-9 _ -`; public, see below |
| `site` | empty: the page's own origin | a host with an optional port, no scheme or path; the SDK always posts HTTPS |
| `service` | `firemage` | 1-64 of `a-z 0-9 . _ -`, starting alphanumeric |
| `env` | `production` | same rule as `service` |
| `session_sample_rate` | `100` | integer, 0 to 100 |

The startup log prints `rum: off` or `rum: on, site <self or host>, organization <org>`, never the token. The
settings ride on `GET /v1/browser/session` and the login responses only beside a signed-in `user`; an anonymous or
API-token caller never receives them. Signing out, or the session expiring, denies new collection before
clearing identity. The SDK may still flush previously captured or in-flight data.

## Where events go

- **Through a relay.** Leave `site` empty. The SDK posts to `https://<page host>/rum/v1/<organization>/rum`, and a
  reverse proxy in front of the server forwards that path to OpenObserve, adding a real token on the way. The
  `client_token` can then be a placeholder the proxy replaces.
- **Directly.** Set `site` to OpenObserve's host. Use the RUM token of a dedicated OpenObserve user, never root's,
  which is valid for every organization, and add the app's origin to OpenObserve's `ZO_CORS_ALLOWED_ORIGINS`. The SDK
  sends the token in the `o2-api-key` query parameter, which OpenObserve does not store. With `site` set, the server
  adds `https://<site>` to the page's `connect-src`.

`client_token` is public: every signed-in viewer can read it. A RUM token can only write to OpenObserve's RUM ingest
routes and reads nothing.

## What leaves the page

When RUM is on, events carry what identifies a bug. The only exception is credentials: one function in the loader
redacts them from every URL, header, JSON field and message before an event leaves the page.

- Views by full URL, fragment route and query included.
- The user's UUID as `usr.id`, never a username or email.
- Errors with their real message and stack. Each has `context.error_kind`: `server`, `transport`, `local`, `panic`
  or `uncaught`. A failed API request adds `context.http_status`, `context.http_method`, `context.url`,
  `context.route` (a configured `/v1/` template, else the path with id-like segments as `*`) and the server's body as `context.server_error`. Rust errors and
  panics add `context.error_target`, `source_file`, `source_line`, `source_column` and the event's tracing fields.
  Errors group by kind, method, route and status, else by type and source location.
- Requests only when they failed (status 0 or at least 400, aborts excluded) or took at least a second; serial-log
  reads, which stay open, only when they fail.
- Clicks, named by the nearest `data-rum-action` attribute, else by the clicked element's text (redacted), else its
  tag. Inputs stay masked (`defaultPrivacyLevel: mask-user-input`).

Redaction replaces with `[redacted]` the `Authorization`, `Cookie`, `Set-Cookie` and CSRF headers, URL userinfo,
`Bearer`, `Basic` and `token` credentials, JWTs, Vault, ntfy, GitHub, GitLab, LiftFG and `sk-` key prefixes, and the value of every key
whose words include token, secret, password, auth, cookie, signature, sig, csrf or credential, a key such as
`api_key`, and session identifiers (`session`, `sessionid`, `sid`, `JSESSIONID`). A record's `session_id` is kept.
In an OAuth callback `code` and `state` go too. GPS coordinates are redacted the same way: the values of `lat`,
`lon`, `lng`, `latitude`, `longitude`, `coords` and `coordinates` (GeoJSON arrays included), a `location` or
`position` that holds a coordinate pair, and decimal coordinate pairs in text; other numbers are sent. The key, line
and event always stay. An SDK error whose unmodifiable causes hold a credential or coordinates is re-emitted once
through `addError`, redacted, with its causes in `context.causes` and `context.rum_reemitted` set.
Redacting twice changes nothing.

Session replay and the SDK's own telemetry are off. The SDK keeps its session in `localStorage` (`_oo_s_v2`) and sets
no cookie. WebSocket traffic is never recorded.

## The SDK

`webui/provider-rum/rum-sdk.toml` pins `@openobserve/browser-rum` 0.4.3 by the SHA-256 of its npm tarball and of the
two files the build takes from it. `just cargo-ui-build` runs `webui/provider-rum/fetch-rum-sdk.sh`, which downloads the
tarball over HTTPS from `npm_config_registry` (no default: unset stops the build), refuses any other bytes and writes
`assets/vendor/openobserve-rum.js` with its Apache-2.0 licence into the built web UI, beside the vendored xterm. The
server embeds both and serves the bundle at `/assets/vendor/openobserve-rum.js`. The bundle is never committed.

## Client error logging and server correlation

`webui/logging` initializes the browser's single tracing subscriber before Dioxus. Each ERROR event reaches the loader
with its message and fields; API failures report every rejection (4xx and 5xx) except 401 and 403, unreadable bodies,
interrupted transports and local request bugs, each with its method, path, status and server body. The panic hook sends the panic message
and location and preserves the prior local hook. The SDK's console copies of those errors are dropped. An explicit
Rust panic and an uncaught Wasm abort can create two rows.

Consent starts denied; the loader names the accepted opaque user, then grants collection. Auth adopts settings only
after its session revision guard accepts a response. Sign-in and sign-out deny new collection before awaiting the
server; buffered events may still flush.

When server tracing is initialized, W3C propagation and response links are limited to this page's
parsed HTTPS API origin. Identity baggage stays off. Failed/slow resources remain, with bounded
sampling of other correlated requests. The browser's compiled source_revision and the configured
server_source_revision are distinct.
