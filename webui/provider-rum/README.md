# provider-rum

Browser RUM for the web UI ([docs/RUM.md](../../docs/RUM.md)).

- `provider` crate in the desktop web UI; `provider-auth` calls `use_rum` with the session.
- `src/rum.js` is the loader every app shares (RUM contract v3): it validates the server's settings, loads the pinned
  OpenObserve SDK same-origin from `/assets/vendor/` and redacts credentials from every event in `beforeSend` with
  `rum_redact`, the one redaction the bridge uses too.
- `report_error` takes a `ClientError` (kind, target, source location, message, fields) from `webui/logging`.
- `rum-sdk.toml` pins the SDK's npm tarball and the two files the build takes from it; `ci/webui/build.sh` runs
  `fetch-rum-sdk.sh` into the built `assets/vendor/`. The SDK is never committed.
- `tests/rum.test.mjs` covers the loader and the fetch script and runs in `just node-test-webui` and the `test-rum` gate.
