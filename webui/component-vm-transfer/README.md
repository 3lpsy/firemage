Portable VM configuration export and import.

- `view` crate shared by the VM inventory and detail views.
- Exports catalog aliases and secret names; stored secret values are never fetched.
- Import, Export, refresh and copy share the Configuration heading row above the TOML box.
- Validates resource references before creation or revision-checked updates; live imports must preserve boot-only settings.
- New imports allocate guest addresses for each enabled family; edits retain existing addresses.
