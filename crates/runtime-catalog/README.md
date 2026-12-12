# firemage-runtime-catalog

Catalog file support the runtime's file assets, kernels and snapshot library share.

- `Publication` is the durable intent behind publishing files into the asset or snapshot
  directory. It records only the filenames one publication owns, never a directory sweep, so
  recovery removes what an interrupted publication left and nothing else.
  `recover_catalog_publications` replays the intents of this data directory under each
  catalog's lock at startup.
- `available_alias` derives a rule-abiding alias for a file dropped into a catalog directory.
- `CatalogResourceRevision` captures a catalog source's row and refuses the transfer if the row
  changes before the transfer finishes.

Everything takes the runtime as `&dyn firemage_runtime_host::Core`: the database, config and
named locks are all it needs.
