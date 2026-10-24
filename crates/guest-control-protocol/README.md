Bounded host-to-guest management messages for managed VM helpers.

- Separate privileged vsock ports for control, mount transfers and terminal sessions.
- Typed mount replacement, terminal configuration, freezer, USB attachment, hardware environment and status commands. Ordinary status replies retain their original wire format.
- `HardwareEnvironment` names only `HARDWARE_VARIABLES`, with bounded printable values; it neither reads nor changes the control generation.
- Independent control, mount binding and USB attachment generations; host permissions remain authoritative.
- Raw USB handoff types validate attachment identity, protocol versions and bounded status replies; token debug output is redacted.
- Shared 256 KiB framing and seed bounds, with strict field validation.
