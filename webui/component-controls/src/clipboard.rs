use crate::Icon;
use dioxus::prelude::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/clipboard.js")]
extern "C" {
    #[wasm_bindgen(js_name = copyContent)]
    fn copy_content(kind: &str, value: &str) -> js_sys::Promise;
    #[wasm_bindgen(js_name = terminalCopyBinder)]
    pub fn terminal_copy_binder() -> JsValue;
    #[wasm_bindgen(js_name = observeTerminalCopy)]
    fn observe_terminal_copy(
        id: &str,
        callback: &Closure<dyn FnMut(String, String)>,
    ) -> js_sys::Function;
}

#[derive(Clone, PartialEq)]
pub enum CopySource {
    Text(String),
    File(String),
    Terminal(String),
}

struct TerminalObserver {
    dispose: js_sys::Function,
    _callback: Closure<dyn FnMut(String, String)>,
}

impl Drop for TerminalObserver {
    fn drop(&mut self) {
        let _ = self.dispose.call0(&JsValue::NULL);
    }
}

#[component]
pub fn CopyButton(source: CopySource, label: String, #[props(default)] disabled: bool) -> Element {
    let mut busy = use_signal(|| false);
    let mut feedback = use_signal(String::new);
    let mut terminal_label = use_signal(|| "Copy output".to_owned());
    let observer = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None::<TerminalObserver>)));
    use_drop({
        let observer = observer.clone();
        move || {
            observer.borrow_mut().take();
        }
    });
    let terminal_id = match &source {
        CopySource::Terminal(id) => Some(id.clone()),
        _ => None,
    };
    let label = if terminal_id.is_some() {
        terminal_label()
    } else {
        label
    };
    use_effect(use_reactive((&terminal_id,), move |(terminal_id,)| {
        observer.borrow_mut().take();
        if let Some(id) = terminal_id {
            let callback =
                Closure::<dyn FnMut(String, String)>::new(move |kind: String, value: String| {
                    match kind.as_str() {
                        "label" => terminal_label.set(value),
                        "feedback" => feedback.set(value),
                        _ => {}
                    }
                });
            let dispose = observe_terminal_copy(&id, &callback);
            *observer.borrow_mut() = Some(TerminalObserver {
                dispose,
                _callback: callback,
            });
        }
    }));
    rsx! {
        button {
            class: "icon-button", r#type: "button", title: label.clone(),
            "aria-label": label, disabled: disabled || busy(),
            onclick: move |_| {
                let (kind, value) = match source.clone() {
                    CopySource::Text(value) => ("text", value),
                    CopySource::File(value) => ("file", value),
                    CopySource::Terminal(value) => ("terminal", value),
                };
                busy.set(true);
                feedback.set(String::new());
                let result = copy_content(kind, &value);
                spawn(async move {
                    let error = wasm_bindgen_futures::JsFuture::from(result).await
                        .map(|value| value.as_string().unwrap_or_default())
                        .unwrap_or_else(|_| "Copy failed".into());
                    feedback.set(if error.is_empty() { "Copied".into() } else { error });
                    busy.set(false);
                });
            },
            Icon { name: "copy" }
        }
        if !feedback().is_empty() { span { class: "small clipboard-feedback", role: "status", "{feedback}" } }
    }
}
