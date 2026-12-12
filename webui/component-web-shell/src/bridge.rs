use crate::Target;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/shell.js")]
extern "C" {
    #[wasm_bindgen(js_name = mountShell)]
    fn mount_shell(
        container: &str,
        id: &str,
        csrf: &str,
        onstate: &Closure<dyn FnMut(String, String)>,
        bind_copy: &JsValue,
        bind_interaction: &JsValue,
    ) -> JsValue;
    #[wasm_bindgen(js_name = connectShell)]
    fn connect_shell(handle: &JsValue, body: &str, reset: bool);
    #[wasm_bindgen(js_name = detachShell)]
    fn detach_shell(handle: &JsValue);
    #[wasm_bindgen(js_name = disconnectShell)]
    fn disconnect_shell(handle: &JsValue);
    #[wasm_bindgen(js_name = clearShell)]
    fn clear_shell(handle: &JsValue);
    #[wasm_bindgen(js_name = disposeShell)]
    fn dispose_shell(handle: &JsValue);
}

struct Mounted {
    handle: JsValue,
    _onstate: Closure<dyn FnMut(String, String)>,
}

/// The mounted terminal; commands before mounting or after disposal do nothing.
#[derive(Clone, Default)]
pub struct ShellHandle(Rc<RefCell<Option<Mounted>>>);

impl PartialEq for ShellHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl ShellHandle {
    /// `onstate` hears each connection state and its detail, such as an error or exit code.
    /// A remount disposes the previous terminal and its connection first.
    pub fn mount(
        &self,
        container: &str,
        id: &str,
        csrf: &str,
        onstate: impl FnMut(String, String) + 'static,
    ) {
        self.dispose();
        let onstate = Closure::<dyn FnMut(String, String)>::new(onstate);
        let handle = mount_shell(
            container,
            id,
            csrf,
            &onstate,
            &firemage_webui_component_controls::terminal_copy_binder(),
            &firemage_webui_component_controls::terminal_interaction_binder(),
        );
        *self.0.borrow_mut() = Some(Mounted {
            handle,
            _onstate: onstate,
        });
    }

    /// Clears the output first unless this reconnects the same ephemeral shell.
    pub fn connect(&self, target: &Target, reset: bool) {
        if let Some(mounted) = self.0.borrow().as_ref() {
            connect_shell(&mounted.handle, &target.body().to_string(), reset);
        }
    }

    pub fn detach(&self) {
        if let Some(mounted) = self.0.borrow().as_ref() {
            detach_shell(&mounted.handle);
        }
    }

    /// Closes any connection and clears the output, for a tab that does not attach.
    pub fn disconnect(&self, clear: bool) {
        if let Some(mounted) = self.0.borrow().as_ref() {
            disconnect_shell(&mounted.handle);
            if clear {
                clear_shell(&mounted.handle);
            }
        }
    }

    pub fn dispose(&self) {
        if let Some(mounted) = self.0.borrow_mut().take() {
            dispose_shell(&mounted.handle);
        }
    }
}
