use firemage_webui_routes::navigate_secrets;

/// Secrets page tabs. The explicit `secrets/` segment keeps a secret named `providers` addressable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretsTab {
    Secrets,
    Providers,
}
impl SecretsTab {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Secrets => "secrets",
            Self::Providers => "providers",
        }
    }
}

/// Link target for a tab row.
pub fn href(tab: SecretsTab, item: &str) -> String {
    format!("#credentials/{}/{item}", tab.slug())
}

/// Opens a tab, with the drawer for `item` when given.
pub fn navigate(tab: SecretsTab, item: Option<&str>) {
    match item {
        Some(item) => navigate_secrets(&format!("{}/{item}", tab.slug())),
        None => navigate_secrets(tab.slug()),
    }
}
