# view-services

First-class Services catalog at `#services`, directly below Mounts.

- Search and protocol filters lead to expandable listener and route details.
- `#services/new` and `#services/{id}/edit` open the shared service editor page for administrators, for transactional definition and VM binding updates. The catalog keeps its expanded row and cached rows while they are open.
- Live status distinguishes inactive jobs from active routes; publishing never starts a VM.
- Traffic views retain expanded rows while refreshing cumulative connection metadata.
