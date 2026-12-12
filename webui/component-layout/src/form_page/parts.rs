use super::{Crumb, FormActions, FormHeading, SectionSpec, dom};
use dioxus::prelude::*;

/// Breadcrumb trail ending in the current step. With `onback`, the first crumb returns to a
/// mounted draft instead of following its link.
#[component]
pub(super) fn Breadcrumb(
    heading: FormHeading,
    onback: Option<EventHandler<()>>,
    busy: bool,
) -> Element {
    rsx! {
        div { class: "vm-page-breadcrumb",
            for (index, crumb) in heading.crumbs.into_iter().enumerate() {
                Step { key: "{index}", crumb, onback: if index == 0 { onback } else { None }, busy }
            }
            span { "{heading.current}" }
        }
    }
}

#[component]
fn Step(crumb: Crumb, onback: Option<EventHandler<()>>, busy: bool) -> Element {
    rsx! {
        if crumb.href.is_empty() {
            span { "{crumb.label}" }
        } else if let Some(onback) = onback {
            a { href: crumb.href, "aria-disabled": "{busy}",
                onclick: move |event| { event.prevent_default(); if !busy { onback.call(()); } },
                "{crumb.label}"
            }
        } else {
            Link { to: crumb.href, "{crumb.label}" }
        }
        span { "/" }
    }
}

/// Section index: each button opens its section and scrolls to it.
#[component]
pub(super) fn Index(label: String, sections: Vec<SectionSpec>) -> Element {
    rsx! {
        nav { class: "form-index", "aria-label": "{label}",
            for spec in sections {
                button { key: "{spec.id}", r#type: "button", "aria-controls": spec.id,
                    onclick: move |_| dom::reveal_section(spec.id), "{spec.title}"
                }
            }
        }
    }
}

/// Cancel and the primary button. Pages submit their form; dialogs call `onsubmit` directly.
#[component]
pub(super) fn Buttons(
    actions: FormActions,
    oncancel: EventHandler<()>,
    onsubmit: Option<EventHandler<()>>,
) -> Element {
    rsx! {
        div { class: "actions end",
            button { r#type: "button", disabled: actions.busy, onclick: move |_| oncancel.call(()), "Cancel" }
            button { class: "primary", r#type: if onsubmit.is_some() { "button" } else { "submit" },
                disabled: actions.busy || actions.blocked,
                onclick: move |_| if let Some(onsubmit) = onsubmit { onsubmit.call(()) },
                "{actions.submit}"
            }
        }
    }
}
