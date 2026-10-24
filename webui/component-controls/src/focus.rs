use wasm_bindgen::JsCast;

/// Keyboard focus moves within a dialog or menu; Next and Previous wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    First,
    Last,
    Next,
    Previous,
}

/// Index to focus among `len` items; an unknown `current` enters at either end.
pub fn step(current: Option<usize>, len: usize, direction: Step) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match (direction, current.filter(|index| *index <= last)) {
        (Step::First, _) | (Step::Next, None) => 0,
        (Step::Last, _) | (Step::Previous, None | Some(0)) => last,
        (Step::Next, Some(index)) => (index + 1) % len,
        (Step::Previous, Some(index)) => index - 1,
    })
}

pub fn active() -> Option<web_sys::HtmlElement> {
    web_sys::window()?
        .document()?
        .active_element()?
        .dyn_into()
        .ok()
}

/// Help dialogs can sit inside field labels; passive clicks must not activate the outer input.
pub fn is_outer_label_click(data: &dioxus::html::MouseData) -> bool {
    let Some(target) = data
        .downcast::<web_sys::MouseEvent>()
        .and_then(|event| event.target())
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return false;
    };
    let Some(dialog) = target.closest("[role=dialog]").ok().flatten() else {
        return false;
    };
    if dialog.closest("label").ok().flatten().is_none() {
        return false;
    }
    let interactive = target
        .closest("a[href],button,input,select,textarea,summary,label,[contenteditable]:not([contenteditable=false])")
        .ok()
        .flatten();
    !interactive.is_some_and(|element| dialog.contains(Some(&element)))
}

pub fn focus_id(id: &str) {
    if let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id(id))
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = element.focus();
    }
}

/// Moves focus among the items of the menu with `menu_id`.
pub fn focus_menu_item(menu_id: &str, direction: Step) {
    if let Some(items) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            let selector = format!("#{menu_id} [role=menuitem]");
            document.query_selector_all(&selector).ok()
        })
    {
        focus_in(items, direction);
    }
}

/// Keep keyboard navigation inside the most recently opened dialog.
pub fn trap_tab(backwards: bool) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(dialogs) = document.query_selector_all("[role=dialog]") else {
        return;
    };
    let Some(dialog) = dialogs
        .item(dialogs.length().saturating_sub(1))
        .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
    else {
        return;
    };
    let Ok(nodes) = dialog.query_selector_all("button:not(:disabled),a[href],summary,input:not(:disabled),textarea:not(:disabled),select:not(:disabled),[tabindex='0']:not(:disabled)") else { return; };
    focus_in(
        nodes,
        if backwards {
            Step::Previous
        } else {
            Step::Next
        },
    );
}

/// Focuses the visible element `direction` steps from the focused one.
fn focus_in(nodes: web_sys::NodeList, direction: Step) {
    let elements: Vec<web_sys::HtmlElement> = (0..nodes.length())
        .filter_map(|index| nodes.item(index)?.dyn_into().ok())
        .filter(|element: &web_sys::HtmlElement| {
            element.offset_width() > 0 || element.offset_height() > 0
        })
        .collect();
    let focused = active();
    let current = elements
        .iter()
        .position(|element| Some(element) == focused.as_ref());
    if let Some(next) = step(current, elements.len(), direction) {
        let _ = elements[next].focus();
    }
}

#[cfg(test)]
#[path = "tests/focus_tests.rs"]
mod tests;
