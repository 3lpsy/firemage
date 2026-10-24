# component-code

Highlighted code editing and display for scripts and configuration.

- `component` crate in the desktop web UI.
- `CodeEditor` paints escaped tokens under one native textarea, which keeps typing, selection, undo and find. The paint layer is `aria-hidden` and follows the textarea's scroll; above 128 KiB it is hidden and the textarea shows plain text.
- `CodeView` shows read-only highlighted text in a console block.
- `Syntax` covers shell, TOML, JSON, YAML and plain text (`ALL`, `label`, `slug` for selects); `Syntax::detect` uses the file extension, then a shell shebang. `is_likely_text` rejects known binary extensions.
- Tokenizers work line by line with the state a line inherits (open quotes, heredocs, multi-line TOML strings, YAML block scalars), so unchanged lines keep their nodes between edits. Tokens always reproduce the source bytes; content is never parsed as HTML.
- Opt-in props, used only by the asset page: `gutter` (line numbers for the scrolled window only, so its cost does not grow with the file; a lit caret line; marks on lines that differ from `baseline`), `status` with `status_start`/`status_end` slots around Ln/Col, and `fill` for full height.
