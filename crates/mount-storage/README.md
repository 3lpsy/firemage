AWS and Garage object endpoints for synchronized mounts.

- Ordinary keys hold files; object metadata describes directories, links and permissions. ETag/size pairs cache verified hashes; fresh HEAD requests refresh metadata without downloading unchanged bodies. Scan and read payloads share an asynchronous transfer-rate limit.
- The trusted broker receives an immutable bucket/prefix grant and credential provider. Workers receive an endpoint socket without credentials.
- Every request and cached scan rechecks parent authorization. Mandatory scans are fresh; periodic callers can share a scan for five seconds. Mutations use fresh path checks and invalidate cached scans.
- Disposable probes verify conditional put, delete and multipart completion behavior. Unsupported guarantees require explicit coordinator-only authorization.
- Multipart transfer uses bounded parts and private recovery records. A crash between upload creation and recording its ID can leave an orphan for bucket lifecycle cleanup.
- Sidecar collection audits all object headers, including ignored objects, and defers during pending uploads. External writers must not copy or mutate Firemage metadata headers or its private namespace.
