Optional Web Shell view hosted by the VM inspector and full VM page.

- `Settings` provides the create/edit form's switch and shell argv input.
- Administrators can enable access live when guest capabilities permit; older helpers show their restart requirement.
- Session sub tabs list the main process, configured and running named sessions (`firemage_wire::session_listing`) and the ephemeral shell. A line under them shows name, user, state and program. Selecting a running session attaches; a not-started one waits for Start.
- `shell.js` owns xterm and one connection: single-use WebSocket tickets that name only the target, bounded queues, resize and detach. Rust owns status and controls.
- Leaving the view closes an ephemeral shell; named sessions and the main process detach. ttyS0 stays in the independent Serial view.
- The panel remembers the selected session per signed-in user and VM. It restores listed or configured sessions and falls back to an ephemeral shell when the saved session is gone. Explicit full-screen routes take precedence.
- The shared VM heading keeps connection status, copy and connect/disconnect actions together.
