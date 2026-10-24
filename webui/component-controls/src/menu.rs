use crate::{
    Icon,
    focus::{self, Step},
};
use dioxus::prelude::*;

/// Menu button `#{id}-button` opening `#{id}-menu`, whose `children` are `MenuItem`s and `hr.menu-separator`.
/// Selecting an item, Escape or an outside click closes it and refocuses the button; Tab closes it.
#[component]
pub fn Menu(
    id: String,
    trigger: Element,
    #[props(default = VNode::empty())] header: Element,
    #[props(default)] title: String,
    /// Highlights the closed button, e.g. while one of its items is the current page.
    #[props(default)]
    active: bool,
    children: Element,
) -> Element {
    // Some(first focus) while open.
    let mut open = use_signal(|| None::<Step>);
    let button_id = format!("{id}-button");
    let close = {
        let button_id = button_id.clone();
        move || {
            open.set(None);
            focus::focus_id(&button_id);
        }
    };
    let menu_id = format!("{id}-menu");
    let is_open = open().is_some();
    rsx! {
        div { class: "menu-anchor",
            button {
                id: "{button_id}",
                class: if active || is_open { "menu-trigger active" } else { "menu-trigger" },
                r#type: "button",
                title: "{title}",
                "aria-haspopup": "menu",
                "aria-expanded": "{is_open}",
                "aria-controls": if is_open { "{menu_id}" },
                onclick: move |_| open.set(if is_open { None } else { Some(Step::First) }),
                onkeydown: move |e| {
                    let first = match e.key() {
                        Key::ArrowDown => Step::First,
                        Key::ArrowUp => Step::Last,
                        _ => return,
                    };
                    e.prevent_default();
                    open.set(Some(first));
                },
                {trigger}
            }
            if let Some(first) = open() {
                div {
                    class: "menu-backdrop",
                    onclick: {
                        let mut close = close.clone();
                        move |_| close()
                    },
                }
                div {
                    class: "menu-popover",
                    // A click on the header keeps focus on the menu, so arrow keys and Escape still work.
                    onmousedown: |e| e.prevent_default(),
                    onmounted: {
                        let menu_id = menu_id.clone();
                        move |_| focus::focus_menu_item(&menu_id, first)
                    },
                    {header}
                    div {
                        id: "{menu_id}",
                        role: "menu",
                        "aria-labelledby": "{button_id}",
                        onclick: {
                            let mut close = close.clone();
                            move |_| close()
                        },
                        onkeydown: {
                            let menu_id = menu_id.clone();
                            let mut close = close.clone();
                            move |e: KeyboardEvent| {
                                let direction = match e.key() {
                                    Key::ArrowDown => Step::Next,
                                    Key::ArrowUp => Step::Previous,
                                    Key::Home => Step::First,
                                    Key::End => Step::Last,
                                    Key::Escape => {
                                        e.stop_propagation();
                                        return close();
                                    }
                                    Key::Tab => return open.set(None),
                                    _ => return,
                                };
                                e.prevent_default();
                                focus::focus_menu_item(&menu_id, direction);
                            }
                        },
                        {children}
                    }
                }
            }
        }
    }
}

/// One `role=menuitem` entry; `current` marks the page it opens as the current one.
#[component]
pub fn MenuItem(
    icon: String,
    label: String,
    #[props(default)] current: bool,
    onselect: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            class: "menu-item",
            r#type: "button",
            role: "menuitem",
            tabindex: "-1",
            "aria-current": if current { "page" },
            onclick: move |_| onselect.call(()),
            Icon { name: icon }
            "{label}"
        }
    }
}
