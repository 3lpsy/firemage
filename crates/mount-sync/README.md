# firemage-mount-sync

Durable reconciliation for synchronized mounts.

- Three-way comparisons use content, guest identity and binding generation; first attachments never infer deletions, and each direction preserves additions on its authoritative side.
- Private bounded plans and checksummed records flush intents before writes and outcomes before settlement. Up to 64 independent ordinary files share barriers; topology and hardlink changes stay separate. Version-1 journals remain readable.
- Partial progress preserves each attachment's accepted comparisons and publishes only acknowledged source effects. Uncertain writes are resolved by fresh scans and the conflict policy; recovery never replays stale writes.
- Typed filesystem races retry within one actual-work deadline; staging failures discard partial captures. Directory removal needs a complete scan proving only ignored or skipped children remain and every other entry still matches accepted progress.
- Files stream in bounded chunks through one shared bidirectional rate budget; cooperative cancellation is checked during hashing, transfers and rate waits, and priority work yields at durable boundaries.
- Source identities require explicit rebinding. Baselines retain comparison metadata; file contents exist only while transfers or interrupted work need them, bounded by twice the configured tree size. Completed transfers release their staging objects.
- Opening old state discards archived versions while preserving active transaction pins. File history and historical restoration are not supported.
