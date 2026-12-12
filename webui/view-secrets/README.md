# view-secrets

Administrator Secrets page at `#secrets` with Secrets and Credential providers tabs on the shared catalog layout.

- Routes: `#secrets/secrets[/{name}]` and `#secrets/providers[/{id}]`. Bare and unknown paths open Secrets; extra segments keep the tab and select nothing.
- Lists only the signed-in owner's secret names and update times. Values are write-only; Replace value never fetches the stored value.
- Drawers read the fetched lists. A secret's drawer lists the credential providers that refer to it; a provider's drawer links its secrets and marks missing ones.
- Providers use named secret references or authorized IMDSv2 profiles. Edits carry the revision read when the dialog opened, so stale saves are rejected.
- Create and edit stay dialogs; a save refreshes both lists and opens the saved item's drawer. The server enforces administrator access and deletion protection.
