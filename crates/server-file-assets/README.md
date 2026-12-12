# firemage-server-file-assets

The `/v1/assets` handlers: list, limits, upload, URL and Git import, refresh, aliases, source views, content download and replacement, and the text view.

- Every call works in the caller's own library. Changes require an administrator (`AdminIdentity`, checked before the body is read) and are recorded in the activity log.
- `GET .../content` downloads as an attachment with an `ETag` of the sha256. `PUT .../text` saves only while `If-Match` holds the current sha256; the source revision check for `PUT .../source` is the runtime's.
