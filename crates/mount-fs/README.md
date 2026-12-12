# firemage-mount-fs

Linux filesystem endpoint for host, remote CLI, and guest mounts.

- Descriptor-relative operations require `openat2` confinement and never follow directory symlinks.
- Replacements use marked private staging, verified digests, fsync, and atomic rename; scans safely reclaim interrupted staging.
- Scans protect incomplete hardlink groups without blocking unrelated files; complete groups link freshly installed inodes.
- Bounded issues report special files, unsafe links, per-file limits and unstable entries; protected paths never become deletions.
- Ignores apply before walking excluded trees. Visible hardlinks into excluded trees remain untouched.
- Explicit user xattrs and endpoint permissions constrain metadata; privileged bits are stripped.
- Descriptor-rooted inotify watches work for guest and host endpoints; periodic metadata scans catch missed changes.
- Digests cache exact inode metadata versions; coarse timestamps and changed metadata require hashing. Payloads remain verified.
- An inotify event drops only the digests of the path it names, everything beneath it and every other link to that file; lost events and each `with_audit_interval` audit drop them all.
- Sparse writes preserve zero-filled holes, and guest destinations require user xattrs for safe staging markers.
