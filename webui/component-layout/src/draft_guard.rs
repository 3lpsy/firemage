use dioxus::prelude::*;
use firemage_webui_component_controls::Confirm;
use firemage_webui_routes::{NavigationGuard, leave, use_navigation_guard};

#[derive(Clone, Copy, PartialEq)]
pub struct DraftGuard {
    navigation: NavigationGuard,
    dirty: Memo<bool>,
    closing: Signal<bool>,
    onclose: EventHandler<()>,
}

/// Keeps each mounted draft registered, including parents retained under subeditors.
pub fn use_draft_guard(dirty: Memo<bool>, onclose: EventHandler<()>) -> DraftGuard {
    DraftGuard {
        navigation: use_navigation_guard(dirty),
        dirty,
        closing: use_signal(|| false),
        onclose,
    }
}

impl DraftGuard {
    pub fn close(mut self) {
        if (self.dirty)() {
            self.closing.set(true);
        } else {
            self.saved();
            self.onclose.call(());
        }
    }

    pub fn saved(self) {
        self.navigation.dismiss();
    }
}

#[component]
pub fn DraftLeaveConfirm(mut guard: DraftGuard, name: String) -> Element {
    let target = (guard.navigation.pending)();
    if !(guard.closing)() && target.is_none() {
        return rsx! {};
    }
    rsx! {
        Confirm { title: "Discard unsaved changes?", label: "Discard changes",
            description: if target.is_some() { "Leaving this page discards all unsaved edits.".to_owned() } else { format!("{name} has unsaved edits. Closing this editor discards them.") },
            onclose: move |_| { guard.closing.set(false); guard.navigation.pending.set(None); },
            onconfirm: move |_| {
                guard.closing.set(false);
                guard.navigation.pending.set(None);
                if let Some(target) = &target {
                    leave(target);
                } else {
                    guard.saved();
                    guard.onclose.call(());
                }
            },
        }
    }
}
