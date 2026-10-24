Mounts catalog page at `#mounts`, with full-page create/edit forms.

- Expanded inventory shows source, attachment paths and polled worker status.
- `#mounts/new` and `#mounts/{id}/edit` use `component-layout`'s `FormPage`: collapsible source, synchronization, host permissions and resource limits sections with summaries, beside a section index. Members see an administrator notice instead.
- Edits retain their original revision and draft on errors; definitions, permissions and quotas are validated before submission.
- Synchronization status distinguishes automatic retries from failures and keeps technical diagnostics in expandable details. Sharing grants remain server-authorized.
- WASM-safe models depend on mount types, never native worker or filesystem crates.
