use crate::model::Draft;
use dioxus::prelude::*;

#[component]
pub fn Input(
    id: String,
    label: String,
    value: String,
    onchange: EventHandler<String>,
    #[props(default)] required: bool,
) -> Element {
    rsx! {
        label { class: "field", r#for: id.clone(), span { "{label}" }
            input { id, value, required, oninput: move |event| onchange.call(event.value()) }
        }
    }
}

#[component]
pub fn AddressFields(mut draft: Signal<Draft>, ipv6: bool) -> Element {
    let (subnet, gateway) = {
        let draft = draft.read();
        if ipv6 {
            (draft.subnet6.clone(), draft.gateway6.value.clone())
        } else {
            (draft.subnet.clone(), draft.gateway.value.clone())
        }
    };
    rsx! {
        div { class: "form-grid",
            Input {
                id: if ipv6 { "network-subnet6" } else { "network-subnet" },
                label: if ipv6 { "IPv6 subnet" } else { "IPv4 subnet" },
                value: subnet, required: true,
                onchange: move |value: String| {
                    let mut draft = draft.write();
                    if ipv6 {
                        draft.gateway6.update_subnet(&value);
                        draft.subnet6 = value;
                    } else {
                        draft.gateway.update_subnet(&value);
                        draft.subnet = value;
                    }
                },
            }
            Input {
                id: if ipv6 { "network-gateway6" } else { "network-gateway" },
                label: if ipv6 { "IPv6 gateway" } else { "IPv4 gateway" },
                value: gateway, required: true,
                onchange: move |value| {
                    if ipv6 { draft.write().gateway6.edit(value); }
                    else { draft.write().gateway.edit(value); }
                },
            }
        }
    }
}
