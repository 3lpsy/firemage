Host authority and observed device state for optional hardware forwarding.

- usbmuxd grants resolve exact UDIDs to authenticated daemon epochs and monotonic VM device IDs.
- Bluetooth grants resolve adapters in the `AdapterScope` (a configured list, or every canonical `/org/bluez/hciN` adapter re-read on each refresh), device ancestry and current unique BlueZ owner; opaque adapter observations support physical USB claim checks and expire on replacement.
- Scan leases are reference counted. GATT operations and notification values require the VM's current exclusive device connection.
- Cached GATT samples belong to the current notification lease. New owners and subscriptions cannot read an earlier lease's sample from BlueZ's shared cache.
- Object identities and connection epochs prevent stale cleanup from touching reused BlueZ paths; interrupted activation closes its backend connection.
- Host-owned shutdown descriptors and generation fences close accepted transports before teardown.
- Typed monitoring records the access method, excludes payloads and measures usbmuxd streams and GATT operations on the host.
