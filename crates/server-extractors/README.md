# firemage-server-extractors

What every HTTP handler crate shares, so handlers can live outside `firemage-server`.

- `error.rs`: `Error` (status and message) and `Result`. Unclassified errors answer 400; the response carries `ErrorText` for the request log. `json_errors` turns extractor rejections into the same JSON shape with quoted input masked.
- `identity.rs`: `Identity` and `AdminIdentity`. `firemage-server` builds them in its request extractors after checking the bearer token or the browser session and CSRF token; nothing else should. `record` writes one activity row for the caller.
- `ownership.rs`: `owned_vm` returns any VM to an administrator and only owned ones to everyone else.
- `ensure!` returns a failed condition as a 400.
- `if_match` parses `If-Match` revisions, `upload_body` streams a bounded request body into a runtime upload, and `disposition` builds header-safe download filenames.
