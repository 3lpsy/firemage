use crate::{Edge, Follow, is_at_edge, scroll_to_edge};
use dioxus::prelude::*;

/// Terminal body plus footer. `id` names the scrolling body; `revision` changes whenever the
/// lines do, so a following view returns to its live end after each render.
#[component]
pub fn LogFrame(
    id: String,
    edge: Edge,
    follow: Signal<Follow>,
    revision: u64,
    count: String,
    children: Element,
) -> Element {
    let mut follow = follow;
    let scroll_id = id.clone();
    let jump_id = id.clone();
    use_effect(use_reactive(
        (&revision, &id, &edge),
        move |(_, id, edge)| {
            if follow.peek().is_following() {
                scroll_to_edge(&id, edge);
            }
        },
    ));
    let state = follow();
    rsx! {
        style { {include_str!("style.css")} }
        div { class: "log-term",
            div { id: "{id}", class: "log-term-body",
                onscroll: move |_| {
                    let mut next = *follow.peek();
                    next.on_scroll(is_at_edge(&scroll_id, edge));
                    if next != *follow.peek() {
                        follow.set(next);
                    }
                },
                {children}
            }
            div { class: "log-term-foot",
                span { "{count}" }
                span { class: if state.is_following() { "log-follow on" } else { "log-follow off" }, role: "status",
                    i {}
                    "{state.label()}"
                    if !state.is_following() {
                        span { class: "log-follow-sep", "·" }
                        button { class: "link", r#type: "button",
                            onclick: move |_| {
                                follow.write().jump();
                                scroll_to_edge(&jump_id, edge);
                            },
                            "Jump to latest"
                        }
                    }
                }
            }
        }
    }
}
