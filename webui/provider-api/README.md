# provider-api

Same-origin JSON requests with cookie credentials and CSRF headers.

- `provider` crate in the desktop web UI, backed by `firemage-apiclient` (`WebTransport`, `ApiProvider`, `use_api`).
- Relative `/v1/` paths only; no bearer tokens in browser storage.
- Returns server error messages with HTTP status codes; `request_status` keeps them as `ApiError` so callers can treat a 409 (`is_conflict`) specially.
- JSON and upload responses from a previous session are rejected before callbacks or expiry notifications.
- VM updates send `If-Match` from the spec being edited. Capability reads never replace that revision.
- Numeric host display uses one authority formatter to bracket IPv6 and canonicalize mapped IPv4 addresses.
