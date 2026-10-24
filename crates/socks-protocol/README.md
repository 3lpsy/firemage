# SOCKS5 protocol

Bounded SOCKS5 framing shared by upstream connections and VM-facing listeners.

`client_handshake` negotiates one permitted authentication method and returns the
proxy's bound address for CONNECT or UDP ASSOCIATE. Request/reply readers and UDP
encoding share validated IPv4, IPv6 and domain-address parsing. Fragmented UDP
packets are rejected. Credentials never appear in errors.

Callers own timeouts, destination authorization, source identity, relay-address
validation, socket lifetimes and UDP association limits. Parsing a request does
not authorize it. BIND and unknown commands are represented so listeners can
return command-unsupported. A zero port is allowed in framing for UDP association
setup; destination operations must reject it. The crate uses Tokio I/O and creates
no sockets or tasks.
