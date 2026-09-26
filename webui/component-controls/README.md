# component-controls

Shared labeled inputs, radios, dialogs, notices, and status displays.

- `component` crate in the desktop web UI.
- Shared by the authenticated app shell and its resource pages.
- `ShellCode` highlights saved scripts using the same escaped tokens as `ShellEditor`.
- `ShellEditor` keeps native textarea editing, selection and scrolling beneath escaped shell highlighting; large scripts use plain coloring.
- `size` formats byte counts (`1.5 KiB`, `3.0 GiB`) for every table that shows disk or traffic sizes.
- Clipboard actions copy literal text, TTY scrollback, or guest text files up to 1 MiB.
- File copying validates UTF-8 and rejects binary contents; clipboard failures remain visible.
