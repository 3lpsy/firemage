Inbound TCP, TLS and HTTP forwarding over broker-supplied guest connections.

- Routes exact hostnames with no default target, DNS lookup or arbitrary destination connector.
- Loads secret-backed TLS identities and verifies guest TLS with public roots, a private CA, certificate/SPKI pins, or explicit insecure trust.
- Bounds connections, handshakes and stream relays; HTTP routes support opt-in WebSocket upgrades.
- Emits payload-free observations for the owner-scoped runtime to attribute to immutable runs.
