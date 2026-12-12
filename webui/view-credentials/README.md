# view-credentials

Credentials page at `#credentials` and the per-VM credentials view ([docs/CREDENTIALS.md](../../docs/CREDENTIALS.md)).

- `Credentials` has the tabs Keys & certificates, Credential providers, Secrets, Server trust and Activity at `#credentials/{tab}[/{id}]`. Providers and Secrets embed `page-secrets`' `Inventory` and are shown to administrators only.
- `VmCredentials` is the VM detail page's credentials tab. It lists the VM's grants with status, agent socket and guest configuration, and edits them as one list `PUT` carrying the revision it read.
- `CredentialPicker` is a server-searched, paged select that keeps the chosen item labelled across pages. The egress view uses it to pick HTTPS client credentials and TLS server trust.
- Administrators edit, rotate, enable, disable and delete keys, import certificates and lock all VMs. A key with VM grants cannot be deleted. Grant access and Unlock for a VM appear to every signed-in user, and the server enforces who may use them.
- Forms run the shared `firemage-wire` validation (`IdentityImport`, `TrustInput`, `IdentityBindingInput`) before sending. Inspect key and certificate posts to `/v1/identities/validate` and shows the algorithm, fingerprint, warnings and any uses that still hold the original secret.
- Chosen files are read in the browser, capped at 1 MiB and sent as base64. The unlock and certificate dialogs clear their passphrase on submit or close. The key editor clears its whole draft after a save or cancel.
- Editing a server trust sends its generation and the fingerprints shown, and requires a confirmation first. Trust with bindings cannot be deleted.
- Test signing and Test TLS handshake call `/v1/identities/{id}/check` for Git signing and HTTPS grants. SSH grants have no test button here.
- Key and grant lists refresh every 15 seconds. Activity filters credential events by credential, VM and outcome.
