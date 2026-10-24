use wasm_bindgen::JsCast;

fn element(id: &str) -> Option<web_sys::Element> {
    web_sys::window()?.document()?.get_element_by_id(id)
}

/// Opens a section's `details` and scrolls it into view (section index buttons).
pub fn reveal_section(id: &str) {
    if let Some(element) = element(id) {
        let _ = element.set_attribute("open", "");
        element.scroll_into_view();
    }
}

/// Focuses a control, which scrolls it into view; used when a subpage opens or returns to its draft.
pub fn reveal(id: &str) {
    if let Some(element) = element(id).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = element.focus();
    }
}

/// Scrolls the window to the top; subpage openers call it so the new page starts at its title.
pub fn scroll_to_top() {
    if let Some(window) = web_sys::window() {
        window.scroll_to_with_x_and_y(0.0, 0.0);
    }
}

/// Enter in a focused input would submit an enclosing form; dialogs nested in a form handle it.
pub(super) fn is_input_focused() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.active_element())
        .is_some_and(|element| element.tag_name() == "INPUT")
}
