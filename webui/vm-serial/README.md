Serial views shared by the VM sidebar and full page: the Serial Output sub tab under Logs, and
Advanced → Firecracker Logs.

- Guest serial and Firecracker diagnostics use separate streams; historical combined logs remain explicitly labeled. A `run` prop scopes both to one Job run; TTY Stream is only offered while that run is live, and a finished run's logs are fetched once instead of polled every 2 s. A `tools` element (the VM page's run picker) joins the toolbar actions.
- Tabs, refresh, copy, download, connection status, and reconnect actions share one toolbar row; nothing sits between it and the output.
- Opening TTY Stream connects automatically. Disconnect and failures retain output; reconnect starts fresh polling and discards pending input.
- Opt-in ttyS0 input requires an existing guest console program and administrator access. Configure it in the VM form.
- Locally bundled xterm.js renders byte-offset output; leaving the stream disposes polling and input handlers.
- Captured output sits in the terminal frame VM Logs uses (`component-log-view`): it opens at its end and follows new output, and scrolling up pauses it, counting new lines, until the reader returns to the end or presses Jump to latest.
