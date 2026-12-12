# firemage-manifest-bundle

Renders a manifest bundle, a manifest directory sent as files with its `${VAR}` values, into the
document `POST /v1/manifests/apply` takes and the file-backed uploads it references. The
server's bundle routes call it; the process environment is never read and no secret value is.
