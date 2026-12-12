# firemage-server-snapshots

The `/v1/snapshots` handlers and the VM save and restore actions.

- Each call resolves the snapshot and VM through their owner, so only an administrator reaches another user's. Every change requires an administrator and is recorded in the activity log.
- Uploads stream into a temporary file in the snapshot directory and answer 413 past the configured size limit; downloads stream the stored file with `no-store`.
