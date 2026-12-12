# page-login

Password and OpenID Connect sign-in: the full page shown before the authenticated app shell,
and the dialog shown over that shell when its session expires.

- Uses `provider-auth` to establish an HttpOnly cookie session and clears the password after each attempt.
- Offers the server's OIDC redirect only when enabled; no bearer credentials enter browser storage.
- Shows expired-session and failed-OIDC messages. The server validates login origin and applies authentication rate limits.
- `SignInAgain` keeps an expired session's pages and their unsaved changes mounted until the same
  user signs back in; another user or Discard drops them.
