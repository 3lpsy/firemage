Host USB inventory, USBFS ownership and restoration.

- Reads bounded kernel-owned sysfs records and pins boot, inode, device number and descriptors; bus addresses alone never establish identity.
- Compares cached endpoints with trusted descriptors; USBFS snapshots also retain cached intervals and link speed.
- Correlates authenticated BlueZ adapter indices with pinned USB ancestry; missing or changing nodes fail closed.
- Shares host-wide device locks with usbmuxd/Bluetooth forwarding; uncorrelated service leases exclude raw attachment.
- Holds exclusive block claims and rechecks network resources before takeover; incomplete restoration keeps the caller's recovery journal.
- Guest messages cannot select host paths or devices. Callers supply authorization and recovery journals.
