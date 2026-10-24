use super::SectionSpec;
use dioxus::prelude::*;

/// Native `details` section: title and right-aligned summary, an optional hint above the
/// fields, and a fieldset that can disable them. The page never controls `open` after mount.
#[component]
pub fn FormSection(
    spec: SectionSpec,
    summary: String,
    #[props(default)] disabled: bool,
    hint: Option<Element>,
    actions: Option<Element>,
    children: Element,
) -> Element {
    rsx! {
        details { id: spec.id, class: "form-section", open: spec.open,
            summary {
                strong { "{spec.title}" }
                span { class: "form-section-summary", "{summary}" }
                if let Some(actions) = actions {
                    span { class: "form-section-actions", onclick: move |event| event.stop_propagation(),
                        {actions}
                    }
                }
            }
            div { class: "form-section-body",
                {hint}
                fieldset { class: "form-section-fields", disabled, {children} }
            }
        }
    }
}
