use base64::{Engine, engine::general_purpose::STANDARD};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;

/// Imports are bounded before they enter form state; only public metadata is previewed.
#[component]
pub fn MaterialFile(
    label: String,
    onchange: EventHandler<String>,
    #[props(default)] disabled: bool,
) -> Element {
    let generation = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(0u64)));
    let alive = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(true)));
    let lifetime = alive.clone();
    use_drop(move || lifetime.set(false));
    let mut error = use_signal(String::new);
    let mut name = use_signal(String::new);
    rsx! {
        label { class: "field", span { "{label}" }
            input { r#type: "file", "aria-label": label, disabled,
                onchange: move |event: FormEvent| {
                    error.set(String::new()); name.set(String::new()); onchange.call(String::new());
                    generation.set(generation.get().wrapping_add(1));
                    let selected = generation.get();
                    let generation = generation.clone();
                    let alive = alive.clone();
                    let files = event.files();
                    spawn(async move {
                        let Some(file) = files.first() else { return; };
                        if file.size() > 1024 * 1024 { error.set("Choose a file no larger than 1 MiB.".into()); return; }
                        let result = file.read_bytes().await;
                        if !alive.get() || generation.get() != selected { return; }
                        match result {
                            Ok(bytes) if bytes.len() <= 1024 * 1024 => { name.set(file.name()); onchange.call(STANDARD.encode(&bytes)); }
                            Ok(_) => error.set("Choose a file no larger than 1 MiB.".into()),
                            Err(_) => error.set("Could not read the selected file.".into()),
                        }
                    });
                }
            }
            if !name().is_empty() { span { class: "small", "{name}" } }
        }
        Notice { message: error() }
    }
}
