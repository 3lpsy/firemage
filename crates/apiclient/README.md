# firemage-apiclient

Dual-target HTTP API client shared by the Firemage web UI and host tests.

- `ApiClient<T: Transport>`: validates `/v1/` paths, attaches `X-CSRF-Token` and `If-Match` headers,
  decodes JSON responses (returning `Value::Null` for empty `204`), and reports every failure once
  through `Transport::report`.
- `Transport`: executes one `ApiRequest` and returns `ApiResponse`. Implement it for in-memory
  tests or browser-specific wrappers such as `firemage-webui-provider-api::WebTransport`.
- `HttpTransport`: uses the browser's `fetch` with same-origin credentials on `wasm32`
  (`HttpTransport::same_origin()`, plus streaming `send_blob`) and `reqwest` over rustls natively.
- `ApiClientError` and `ApiFailure`: classify server, transport, redirect, decode, and local
  request failures so callers and RUM telemetry can treat conflicts, auth refusals, and interrupted
  exchanges consistently.

## Callers

- `firemage-webui-provider-api` (`webui/provider-api`)
- Host unit tests in `crates/apiclient`
