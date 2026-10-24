use super::parts::{Breadcrumb, Buttons, Index};
use super::{FormActions, FormHeading, SectionSpec, dom};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use std::rc::Rc;

/// Create/edit page: breadcrumb, title, `tabs`, errors, an indexed body of `FormSection`s and
/// the actions bar. `class` keeps each page's root modifier (`vm-editor-page`, `mount-editor`).
///
/// - `heading: None` renders the dialog form (no index; Enter in an input submits only it).
/// - An empty `sections` hides the index (VM Full TOML). `error` shows and scrolls on every set.
/// - `hidden` keeps a parent mounted under a subpage; page roots carry no `display` rule.
#[component]
pub fn FormPage(
    #[props(default)] class: String,
    heading: Option<FormHeading>,
    onback: Option<EventHandler<()>>,
    #[props(default)] hidden: bool,
    #[props(default)] sections: Vec<SectionSpec>,
    #[props(default)] index_label: String,
    error: Signal<String>,
    tabs: Option<Element>,
    notices: Option<Element>,
    #[props(default)] disabled: bool,
    impact: Option<Element>,
    actions: FormActions,
    oncancel: EventHandler<()>,
    onsubmit: EventHandler<()>,
    children: Element,
) -> Element {
    let mut errors = use_signal(|| None::<Rc<MountedData>>);
    use_effect(move || {
        if !error().is_empty()
            && let Some(errors) = errors.peek().clone()
        {
            spawn(async move {
                let _ = errors
                    .scroll_to(dioxus::html::ScrollBehavior::Instant)
                    .await;
            });
        }
    });
    let indexed = heading.is_some() && !sections.is_empty();
    let (busy, hint) = (actions.busy, actions.hint.clone());
    let body = rsx! {
        div { class: "form-page-errors", onmounted: move |event| errors.set(Some(event.data())),
            Notice { message: error() }
            {notices}
        }
        fieldset { class: "bare-fieldset", disabled: disabled || busy,
            if indexed {
                div { class: "form-layout",
                    Index { label: index_label, sections }
                    div { class: "form-sections", {children} }
                }
            } else {
                {children}
            }
        }
    };
    let Some(heading) = heading else {
        return rsx! {
            div { class: "modal-form {class}",
                onkeydown: move |event| if event.key() == Key::Enter && dom::is_input_focused() {
                    event.prevent_default();
                    onsubmit.call(());
                },
                div { class: "modal-form-body",
                    {body}
                    {impact}
                    if !hint.is_empty() { p { class: "small muted", "{hint}" } }
                }
                Buttons { actions, oncancel, onsubmit }
            }
        };
    };
    rsx! {
        section { class: "form-page {class}", hidden,
            Breadcrumb { heading: heading.clone(), onback, busy }
            div { class: "heading", h1 { "{heading.title}" } }
            form { class: "form-page-form", novalidate: true,
                onsubmit: move |event| { event.prevent_default(); onsubmit.call(()); },
                {tabs}
                {body}
                {impact}
                div { class: "form-actions",
                    p { class: "small muted", "{hint}" }
                    Buttons { actions, oncancel }
                }
            }
        }
    }
}
