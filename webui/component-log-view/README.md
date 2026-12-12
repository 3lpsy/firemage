Terminal frame shared by the VM log views: VM Logs and Serial Output in `vm-logs` and
`vm-serial`.

- `LogFrame` draws the black terminal body and its footer, which shows a count on the left and
  "Following" or "Paused, N new · Jump to latest" on the right.
- `Follow` is the follow state. A view follows new lines until the reader scrolls away from the
  live end, and follows again once they scroll back or press Jump to latest.
- `Edge` names the live end: the bottom for oldest first, the top for newest first.
- `save_text` downloads text through an object URL, for Download in both views.
