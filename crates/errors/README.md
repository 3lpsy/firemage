# firemage-errors

Marks a failure the code anticipates with the kind of failure it is, so the HTTP layer answers it
with a specific status. A failure nobody marked is unplanned and the server answers 500.

- `Expected` carries a `Kind` and the client-visible message inside an `anyhow::Error`.
- `invalid!` and `ensure_valid!`: request data the caller can correct (400).
- `unauthorized!` and `ensure_authenticated!`: authentication is missing, expired or revoked (401).
- `forbidden!` and `ensure_permitted!`: the caller or a host policy may not make the request (403).
- `not_found!`: the resource the request names does not exist (404).
- `conflict!` and `ensure_state!`: a request the current state refuses (409).
- `too_many!`: a rate limit the request ran into (429).
- `upstream!`: a service the host depends on, such as the VMM, a guest or a registry, failed (502).
- `unavailable!`: a host resource is busy or missing right now (503).

`firemage-server-extractors` maps each kind to its status. Every crate that validates request
data or refuses a state uses these macros in place of `anyhow::ensure!` and `anyhow::bail!`.
