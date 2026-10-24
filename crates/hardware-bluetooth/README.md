Private BlueZ compatibility frontend and bounded D-Bus transport edge.

- Anonymous guest authentication stays separate from the frontend's EXTERNAL identity.
- Fixed framing, handshake, match, pending-call and descriptor limits.
- Driver calls and subscriptions are restricted to the frontend and caller's private bus identity.
- ObjectManager, properties, introspection and signals are rebuilt from a typed device graph.
- Typed discovery/device/GATT operations contain opaque host-authorized handles, never host service destinations.
