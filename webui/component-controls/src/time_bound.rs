use dioxus::prelude::*;

/// Milliseconds since the epoch of a `datetime-local` input value, in the browser's zone.
pub fn datetime_ms(value: &str) -> Option<i64> {
    if value.is_empty() {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let time = js_sys::Date::new(&wasm_bindgen::JsValue::from_str(value)).get_time();
        (!time.is_nan()).then_some(time as i64)
    }
    #[cfg(not(target_arch = "wasm32"))]
    value.parse().ok()
}

/// The `datetime-local` value of `ms` in the browser's zone, to the minute.
pub fn datetime_local(ms: i64) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}",
            date.get_full_year(),
            date.get_month() + 1,
            date.get_date(),
            date.get_hours(),
            date.get_minutes()
        )
    }
    #[cfg(not(target_arch = "wasm32"))]
    ms.to_string()
}

/// A labelled Since or Until input of a filter row (`.net-tools`); `value` is in milliseconds.
#[component]
pub fn TimeBound(
    id: String,
    label: String,
    value: Option<i64>,
    onchange: EventHandler<Option<i64>>,
) -> Element {
    rsx! {
        div { class: "net-time",
            label { class: "net-when", r#for: "{id}", "{label}" }
            input { id: "{id}", class: "when", r#type: "datetime-local", "aria-label": "{label}",
                value: value.map(datetime_local).unwrap_or_default(),
                onchange: move |event| onchange.call(datetime_ms(&event.value())) }
        }
    }
}
