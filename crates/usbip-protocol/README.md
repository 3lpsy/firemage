# firemage-usbip-protocol

Bounded USB/IP request and completion validation for one host-selected device.

- Pure parsing and accounting; no sockets, device access, or guest authorization.
- Host descriptors and independently observed cached endpoints must agree at startup. Layout changes hold their completion and barrier until the host confirms fresh cached configuration, alternates, and endpoint types.
- Inspect exactly 48 header bytes before allocating a frame, then accept the complete frame atomically. Close the transport on any error.
- Pending requests, transfer bytes, UNLINKs, and late-completion metadata have separate bounds. Zero-byte requests count; unresolved cancellation records never expire or permit sequence reuse. Exhaustion closes the session.
- Handles Linux cancellation races, compact isochronous replies, and configuration/interface/reset transitions. IN ISO buffers start at packet offset zero to match Linux's unpacker; failed or canceled layout transitions require reconnecting.
- Callers own authenticated device grants, pinned device/descriptor revalidation, bounded output queues and confirmation deadlines, global resource limits, and forwarding accepted frames in order.
