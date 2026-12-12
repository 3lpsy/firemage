use crate::VmTab;

#[derive(Debug, PartialEq, Eq)]
pub enum VmPath {
    Inventory,
    Create,
    Edit(String),
    /// `run` scopes the tabs to one Job run: `/vms/{id}/runs/{run}/{group}[/{sub}]`.
    Detail {
        id: String,
        tab: VmTab,
        run: Option<String>,
    },
    /// The full-screen Web Shell, `/vms/{id}/shell[/{session}]`; `main` is the main process.
    Shell {
        id: String,
        session: Option<String>,
    },
}
pub fn parse_vm_path(path: &str) -> VmPath {
    let path = crate::split_route_query(path).0;
    if path.is_empty() {
        return VmPath::Inventory;
    }
    if path == "new" {
        return VmPath::Create;
    }
    let (id, suffix) = path.split_once('/').unwrap_or((path, ""));
    if id.is_empty() {
        return VmPath::Inventory;
    }
    if suffix == "edit" {
        return VmPath::Edit(id.into());
    }
    if suffix == "shell" || suffix.starts_with("shell/") {
        let session = suffix.strip_prefix("shell/").map(str::to_owned);
        if session
            .as_ref()
            .is_some_and(|s| s.is_empty() || s.contains('/'))
        {
            return VmPath::Inventory;
        }
        return VmPath::Shell {
            id: id.into(),
            session,
        };
    }
    let (run, suffix) = match suffix.strip_prefix("runs/") {
        Some(rest) => {
            let (run, tab) = rest.split_once('/').unwrap_or((rest, ""));
            if run.is_empty() {
                return VmPath::Inventory;
            }
            (Some(run.to_owned()), tab)
        }
        None => (None, suffix),
    };
    if suffix.matches('/').count() > 1 {
        return VmPath::Inventory;
    }
    VmPath::Detail {
        id: id.into(),
        tab: VmTab::from_slug(suffix),
        run,
    }
}
/// Relative route path (without leading `/`) of a VM tab, optionally scoped to one run.
pub fn vm_tab_path(id: &str, tab: VmTab, run: Option<&str>) -> String {
    match run {
        Some(run) => format!("vms/{id}/runs/{run}/{}", tab.slug()),
        None => format!("vms/{id}/{}", tab.slug()),
    }
}
