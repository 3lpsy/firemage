# component-layout

Shared page layouts for the desktop web UI.

- `component` crate; depends only on `component-controls`. Pages navigate through `EventHandler`s, so no routes or API calls live here.
- `catalog/` frames tabbed list pages (Egress, Secrets): `CatalogHeading`, `CatalogTabs`, `CatalogSearch` with `is_search_match`, `CatalogTable`/`CatalogRow` (linked label, keyboard chevron), `CatalogNote`, and the `CatalogLayout`/`CatalogDrawer`/`CatalogDelete` inspector.
- `form_page/` frames create/edit pages (VM, egress policy and proxy, mount, service map): `FormPage` (breadcrumb, title, section index, errors, actions bar) and `FormSection` (native collapsible `details`). Pages keep `SectionSpec` consts with full DOM ids. Without a heading it renders the dialog form, where Enter in an input submits only that dialog. `AccessRequired` replaces administrator-only pages for members.
- Callers keep keys and state: pages key their inventory per tab so switching tabs drops pending requests; a subpage keeps its parent mounted with `hidden` to retain the draft.
- No CSS of its own. The `.catalog*` and `.form-*` rules live in `webui/app/assets/theme.css`, kept identical to `design/desktop/theme.css`.
