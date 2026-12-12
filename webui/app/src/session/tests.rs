use super::*;
use dioxus::dioxus_core::NoOpMutations;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, PartialEq, Props)]
struct State {
    revision: Rc<Cell<u64>>,
    mounts: Rc<Cell<usize>>,
    drops: Rc<Cell<usize>>,
    cancelled: Rc<Cell<usize>>,
}

struct PendingRequest(Rc<Cell<usize>>);
impl Drop for PendingRequest {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[allow(non_snake_case)]
fn Probe(state: State) -> Element {
    use_hook(|| state.mounts.set(state.mounts.get() + 1));
    use_drop(move || state.drops.set(state.drops.get() + 1));
    use_hook(|| {
        let pending = PendingRequest(state.cancelled.clone());
        spawn(async move {
            let _pending = pending;
            std::future::pending::<()>().await;
        });
    });
    let draft = use_signal(|| "private draft".to_owned());
    rsx! { input { value: draft() } }
}

fn root(state: State) -> Element {
    rsx! {
        SessionBoundary { revision: state.revision.get(),
            Probe { ..state }
        }
    }
}

#[test]
fn account_changes_drop_page_scopes_while_unchanged_polls_preserve_them() {
    let state = State {
        revision: Rc::new(Cell::new(1)),
        mounts: Rc::new(Cell::new(0)),
        drops: Rc::new(Cell::new(0)),
        cancelled: Rc::new(Cell::new(0)),
    };
    let mut dom = VirtualDom::new_with_props(root, state.clone());
    dom.rebuild_in_place();
    assert_eq!((state.mounts.get(), state.drops.get()), (1, 0));
    dom.mark_dirty(ScopeId::APP);
    dom.render_immediate(&mut NoOpMutations);
    assert_eq!((state.mounts.get(), state.drops.get()), (1, 0));
    state.revision.set(2);
    dom.mark_dirty(ScopeId::APP);
    dom.render_immediate(&mut NoOpMutations);
    assert_eq!((state.mounts.get(), state.drops.get()), (2, 1));
    assert_eq!(state.cancelled.get(), 1);
    drop(dom);
    assert_eq!(state.drops.get(), 2);
    assert_eq!(state.cancelled.get(), 2);
}
