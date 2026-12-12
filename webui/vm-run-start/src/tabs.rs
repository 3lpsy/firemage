use dioxus::prelude::*;

/// Dialog tabs in display order. Command needs a managed OCI image, Metadata and Network a network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Userdata,
    Environment,
    Resources,
    Command,
    Metadata,
    Network,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Userdata,
        Tab::Environment,
        Tab::Resources,
        Tab::Command,
        Tab::Metadata,
        Tab::Network,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Tab::Userdata => "Userdata",
            Tab::Environment => "Environment",
            Tab::Resources => "Resources",
            Tab::Command => "Command",
            Tab::Metadata => "Metadata",
            Tab::Network => "Network",
        }
    }
    pub fn shown(is_oci: bool, has_network: bool) -> Vec<Tab> {
        Self::ALL
            .into_iter()
            .filter(|tab| match tab {
                Tab::Command => is_oci,
                Tab::Metadata | Tab::Network => has_network,
                _ => true,
            })
            .collect()
    }
}

/// Shared sub tab bar; the tab whose fields failed validation is marked until the next submit.
#[component]
pub fn TabBar(
    tabs: Vec<Tab>,
    active: Tab,
    invalid: Option<Tab>,
    onselect: EventHandler<Tab>,
) -> Element {
    rsx! {
        div { class: "sub-tab-bar run-start-tabs",
            div { class: "tabs", role: "tablist",
                for tab in tabs {
                    {
                        let is_invalid = invalid == Some(tab);
                        let class = [(tab == active, "active"), (is_invalid, "invalid")]
                            .into_iter()
                            .filter_map(|(on, name)| on.then_some(name))
                            .collect::<Vec<_>>()
                            .join(" ");
                        rsx! {
                            button { r#type: "button", role: "tab", class: "{class}",
                                "aria-selected": if tab == active { "true" } else { "false" },
                                "aria-label": if is_invalid { format!("{}, has errors", tab.label()) } else { tab.label().to_owned() },
                                onclick: move |_| onselect.call(tab),
                                "{tab.label()}"
                            }
                        }
                    }
                }
            }
        }
    }
}
