# page-activity

Recorded control-plane activity at `#activity`, hosted by the authenticated app shell.

- Reads `/v1/activity` with the current browser session.
- Lists time, actor, action and resource; refresh reloads the table.
- This page has no mutation controls. The server scopes the returned records.
