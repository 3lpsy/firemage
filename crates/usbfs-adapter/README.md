Test-only Linux USBFS adapter for an exact host device and a private USB/IP stream.

- Receives device authority as an already-open FD; the parent owns selection, hub-port exclusion and restoration.
- Reuses the bounded USB/IP validator and fresh host layout confirmations.
- Stable asynchronous URB allocations survive cancellation until reap or device close.
- Control, bulk, interrupt and ISO transfers use bounded asynchronous URBs; ISO splits at 128 packets and retains every child until reap.
- Periodic transfers check cached host interval/speed; unsupported polling intervals return an error. USBFS cannot report HCD-adjusted ISO start frames. Production integration remains gated on real acceptance.
- Closing the adapter device destroys pending URBs before their userspace allocations are freed.
