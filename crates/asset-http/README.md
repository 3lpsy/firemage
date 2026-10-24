# Asset HTTP authentication

Binds Secret-backed headers, Basic credentials and SigV4 signing to a source's
exact origin. URL downloads and Git HTTP RPCs share this adapter. Redirects to
other origins receive no source credentials; same-origin requests are signed
again using the captured Secret snapshot.
