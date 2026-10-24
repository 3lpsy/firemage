/// Credential catalogs have independent authorization; the sidebar itself is shared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CredentialsTab {
    #[default]
    Keys,
    Providers,
    Secrets,
    Trust,
    Activity,
}

impl CredentialsTab {
    pub const ALL: [Self; 5] = [
        Self::Keys,
        Self::Providers,
        Self::Secrets,
        Self::Trust,
        Self::Activity,
    ];
    pub fn slug(self) -> &'static str {
        match self {
            Self::Keys => "keys",
            Self::Providers => "providers",
            Self::Secrets => "secrets",
            Self::Trust => "trust",
            Self::Activity => "activity",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Keys => "Keys & certificates",
            Self::Providers => "Credential providers",
            Self::Secrets => "Secrets",
            Self::Trust => "Server trust",
            Self::Activity => "Activity",
        }
    }
    pub fn is_visible_to(self, admin: bool) -> bool {
        admin || !matches!(self, Self::Providers | Self::Secrets)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialsPath {
    pub tab: CredentialsTab,
    pub selected: String,
}

impl CredentialsPath {
    pub fn parse(fragment: &str) -> Self {
        let parts: Vec<_> = fragment
            .trim_start_matches('#')
            .trim_start_matches('/')
            .split('/')
            .collect();
        let (tab, selected) = match parts.as_slice() {
            ["secrets"] | ["secrets", ""] => (CredentialsTab::Secrets, ""),
            ["secrets" | "credentials", tab, rest @ ..] => {
                let tab = match *tab {
                    "providers" => CredentialsTab::Providers,
                    "secrets" => CredentialsTab::Secrets,
                    "trust" => CredentialsTab::Trust,
                    "activity" => CredentialsTab::Activity,
                    _ => CredentialsTab::Keys,
                };
                (tab, if let [item] = rest { *item } else { "" })
            }
            _ => (CredentialsTab::Keys, ""),
        };
        Self {
            tab,
            selected: selected.to_owned(),
        }
    }
    pub fn fragment(&self) -> String {
        let suffix = if self.selected.is_empty() {
            String::new()
        } else {
            format!("/{}", self.selected)
        };
        format!("#credentials/{}{suffix}", self.tab.slug())
    }
}

#[cfg(test)]
#[path = "tests/credentials_tests.rs"]
mod tests;
