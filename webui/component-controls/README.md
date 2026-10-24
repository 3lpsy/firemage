# component-controls

Shared labeled inputs, radios, dialogs, notices, and status displays.

`SectionHeading` aligns a title, optional help dialog and actions. `IconButton`
shares icon sizing and accessible labels. `RowDisclosure` shows right/down
chevrons with the fold's expanded state and isolates clicks from the parent row.

- `component` crate in the desktop web UI.
- Shared by the authenticated app shell and its resource pages.
- `Menu` and `MenuItem` implement a menu button: arrow keys, Home and End move focus; Escape, selection and outside clicks close it and refocus the button.
- `size` formats byte counts (`1.5 KiB`, `3.0 GiB`) for every table that shows disk or traffic sizes.
- Clipboard actions copy literal text, TTY scrollback, or guest text files up to 1 MiB.
- File copying validates UTF-8 and rejects binary contents; clipboard failures remain visible.
- VM update hints share the Applies now, Requires restart and capability-unavailable wording across editors and tabs.
- `AliasHint` sits under name and alias inputs: the rule hint, or the wire rule's message once the typed value breaks it (a stored `previous` name passes).
