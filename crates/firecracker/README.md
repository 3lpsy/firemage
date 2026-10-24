Validated HTTP requests to one caller-supplied Firecracker Unix socket.

- Accepts only GET, PUT and PATCH with restricted ASCII API paths; proxies and redirects are disabled.
- GET requests time out after three seconds; mutations have a 120-second deadline.
- `request` preserves HTTP status and JSON or text bodies; `call` rejects non-success responses, and `state` reads the instance state.
- Callers authorize access and select the socket; this transport has no resource ownership or process checks.
- `minor_release` parses a release's `(major, minor)` and `TESTED_MINOR` names the tested release; snapshot compatibility and `firemage doctor` share them.
- `ensure_static` refuses an ELF that requests a dynamic loader (`PT_INTERP`); the jailer runs Firecracker in a chroot with no loader. Static-pie release binaries pass. Doctor and jailed starts share it.
