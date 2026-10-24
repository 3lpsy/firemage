# page-login

Password and OpenID Connect sign-in page shown before the authenticated app shell.

- Uses `provider-auth` to establish an HttpOnly cookie session and clears the password after each attempt.
- Offers the server's OIDC redirect only when enabled; no bearer credentials enter browser storage.
- Shows expired-session and failed-OIDC messages. The server validates login origin and applies authentication rate limits.
