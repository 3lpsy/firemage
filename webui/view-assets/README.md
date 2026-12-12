# view-assets

Uploaded file library at the desktop `assets` route and one asset's page at `#assets/{id}`.

- Page crate hosted by the authenticated app shell; lists the current owner's assets.
- Administrators get Edit on rows up to 1 MiB without a binary extension. `#assets/{id}` is administrator only: title row (Download, Replace file, Revert, Save with Ctrl+S), meta line, the full-height `CodeEditor` with gutter and a status strip (syntax, LF/CRLF, size against the cap, Unsaved) and a collapsed Used by table. Non-text assets keep Download and Replace file.
- Saves send `If-Match` with the loaded sha256. The editor stays editable while a save runs; the text sent becomes the saved baseline, so later typing stays Unsaved. A 409 keeps the draft. Reload takes the newer version and Overwrite saves over it, each after a confirm. Unsaved drafts hold navigation through `routes::use_leave_guard`.
- Searches typed asset records by alias or original filename and shows VM reference counts.
- Administrators upload files up to the configured server limit, default 1 GiB, and edit aliases unique to their library.
- Add asset opens a dialog for file upload or server download from an HTTPS URL on a public or allowlisted host, with an optional SHA-256 checksum.
- Alias and download guidance lives in information popups beside field labels; catalog refresh uses an icon.
- Replace file uploads new contents for an existing asset in place, keeping its ID and alias. The dialog lists VMs that attach the asset or use it as userdata, with their state, and notes that running or paused VMs keep the current file until their next start.
- Deletion requires confirmation and is disabled for attached files; the server enforces references and ownership.
