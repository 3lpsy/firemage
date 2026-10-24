Resolve explicitly authorized AWS credentials for host-side requests.

- Stored providers use an owner-scoped vault resolver; IMDSv2 providers use a filtered host-profile map.
- Metadata requests use tokens, bounded responses, the host profile’s explicit route, no redirects and no IMDSv1 fallback.
- Temporary access key, secret, session token and expiry refresh as one in-memory bundle with failure backoff.
- Callers authorize provider ownership and host use before resolution. Credentials have redacted Debug output.

Stored AWS providers resolve all named Secret fields in one batch, including
Vault-backed fields. `resolve_with_stamp` returns the dependency stamp alongside
the AWS bundle so retained callers can reauthorize it during requests. Vault
providers produce Secret values and cannot be selected as AWS providers.

Host metadata profiles default to Direct. A profile may name an owned proxy in
`connection`; only the owners granted that profile can use it. The metadata
address remains a validated literal. A proxy reaches the instance visible from
that proxy, which can differ from the Firemage host. Route and credential changes
revoke cached metadata bundles; failed refreshes cannot return the old bundle.
