Shared HTTP/1.1 WebSocket handshake validation.

- Validates request keys, versions, Connection nominations and bounded headers.
- Checks the response accept digest and offered subprotocols/extensions before an opaque relay begins.
- Used by inbound service publishing and outbound egress interception.
