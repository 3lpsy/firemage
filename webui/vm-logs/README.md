The VM Logs sub tab under Logs: one VM's event log from the `/v1/vms/{id}/vm-logs` API.

- The summary line counts the whole log (errors, warnings, lines, first line) and names a
  Job's current run. Copy takes the loaded lines, Download exports every filtered line as JSON
  lines, and Clear (administrators) asks first.
- The filter row (sources with counts, minimum level, search, Since, Until, sort) is applied by
  the server after a short debounce, and what differs from the defaults (level Error, oldest
  first) is kept in the fragment, `#vms/{id}/logs?level=warn&q=disk`, so a view can be shared.
- The view opens on the newest page and tails new records over server-sent events with the
  same filters. It follows the live end until the reader scrolls away (`component-log-view`).
- Field values are shown as the server stored them; the server scrubs them before storage.
- `view-vm-detail` renders it for `VmTab::Logs(LogsTab::VmLogs)`.
