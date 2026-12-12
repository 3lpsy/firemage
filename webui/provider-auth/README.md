# provider-auth

In-memory browser session state for password and OIDC login.

- `provider` crate in the desktop web UI.
- Shared by the authenticated app shell and its resource pages.
- `session_revision` changes only when another user signs in or the user signs out, so an expired
  session's pages stay mounted (`is_suspended`) until the same user signs back in.
