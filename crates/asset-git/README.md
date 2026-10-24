# Git assets

Fetches HTTPS and SSH repositories through the outbound route and authorization
checks. Custom libgit2 transports use the routed HTTP client or a routed russh
stream. Host trust is supplied by the runtime; no SSH agent, ambient credentials,
external Git command or system Git configuration participates in fetches.
Known authentication, host trust and HTTP status failures retain safe diagnostic
categories across libgit2 callbacks. Raw remote error text is not exposed.

A bounded pack scan checks object expansion before libgit2 indexes it. Selected
checkouts preserve executable files and safe symlinks. Optional submodules use
committed gitlinks and separate origin checks. Committed `.gitmodules` files must
be regular files without config includes, checked before checkout can read host
paths through libgit2's submodule parser. The published GNU tar contains a
standalone checkout and sanitized `.git` metadata. Git LFS pointers stay files.
