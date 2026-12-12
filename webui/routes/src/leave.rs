use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, closure::Closure};

/// The page holding unsaved edits: its normalized path and where a blocked target lands.
struct Guard {
    id: usize,
    path: String,
    pending: Signal<Option<String>>,
}

thread_local! {
    static GUARDS: RefCell<Vec<Guard>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn current_path() -> String {
    crate::normalize_path(&crate::query::current_location())
}

/// Holds navigation away from the current route while `dirty`. A blocked target lands in the
/// returned signal for the page's discard confirm, which calls `leave`; closing the tab asks
/// through `beforeunload`.
pub fn use_leave_guard(dirty: Memo<bool>) -> Signal<Option<String>> {
    use_navigation_guard(dirty).pending
}

#[derive(Clone, Copy, PartialEq)]
pub struct NavigationGuard {
    pub pending: Signal<Option<String>>,
    id: usize,
    dismissed: Signal<bool>,
}

impl NavigationGuard {
    /// Disarms only this editor before a successful save or confirmed local close.
    pub fn dismiss(mut self) {
        self.dismissed.set(true);
        GUARDS.with(|guards| guards.borrow_mut().retain(|guard| guard.id != self.id));
    }
}

pub fn use_navigation_guard(dirty: Memo<bool>) -> NavigationGuard {
    let pending = use_signal(|| None);
    let dismissed = use_signal(|| false);
    let id = use_hook(|| {
        NEXT_ID.with(|next| {
            let id = next.get();
            next.set(id + 1);
            id
        })
    });
    let path = use_hook(current_path);
    let unload = use_hook(|| {
        Rc::new(Closure::<dyn FnMut(web_sys::BeforeUnloadEvent)>::new(
            |event: web_sys::BeforeUnloadEvent| {
                event.prevent_default();
                event.set_return_value("unsaved");
            },
        ))
    });
    // Disarming clears only this page's guard; the listener is removed either way.
    let armed = use_hook(move || {
        Rc::new(move |is_armed: bool| {
            GUARDS.with(|guards| {
                let mut guards = guards.borrow_mut();
                if is_armed {
                    if !guards.iter().any(|guard| guard.id == id) {
                        guards.push(Guard {
                            id,
                            path: path.clone(),
                            pending,
                        });
                        guards.sort_by_key(|guard| guard.id);
                    }
                } else {
                    guards.retain(|guard| guard.id != id);
                }
            });
            if let Some(window) = web_sys::window() {
                let callback = unload.as_ref().as_ref().unchecked_ref();
                let _ = if is_armed {
                    window.add_event_listener_with_callback("beforeunload", callback)
                } else {
                    window.remove_event_listener_with_callback("beforeunload", callback)
                };
            }
        })
    });
    use_effect({
        let armed = armed.clone();
        move || armed(dirty() && !dismissed())
    });
    use_drop(move || armed(false));
    NavigationGuard {
        pending,
        id,
        dismissed,
    }
}

/// False when a guard holds unsaved edits for another route; the guard's page then confirms.
/// Sidebar and menu buttons check this before they navigate.
pub fn is_leave_allowed(target: &str) -> bool {
    let normalized = crate::normalize_path(target);
    let blocked = GUARDS.with(|guards| {
        guards
            .borrow()
            .iter()
            .rev()
            .find(|guard| guard.path != normalized)
            .map(|guard| guard.pending)
    });
    match blocked {
        Some(mut pending) => {
            pending.set(Some(normalized));
            false
        }
        None => true,
    }
}

/// Returns the guarded route to restore when `target` is blocked by unsaved edits.
pub fn blocked_restore_path(target: &str) -> Option<String> {
    if is_leave_allowed(target) {
        return None;
    }
    GUARDS.with(|guards| guards.borrow().last().map(|guard| guard.path.clone()))
}

/// Leaves for `target` after the page confirmed discarding its edits.
pub fn leave(target: &str) {
    GUARDS.with(|guards| guards.borrow_mut().clear());
    crate::navigation::push_path(&crate::normalize_path(target));
}

/// Undoes a browser Back/Forward route change a guard blocked, without adding a history entry.
pub(crate) fn is_route_change_blocked() -> bool {
    let target = current_path();
    let Some(restore) = blocked_restore_path(&target) else {
        return false;
    };
    if let Some(history) = web_sys::window().and_then(|window| window.history().ok()) {
        let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&restore));
    }
    true
}
