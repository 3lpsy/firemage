use dioxus::prelude::*;
use firemage_webui_component_controls::{Notice, ResourceConnectionField};
use firemage_wire::{Asset, OutboundConnection};
use serde_json::Value;

/// The TOML editor retains source ownership; each route control edits only its matching asset.
#[component]
pub fn StorageConnections(mut text: Signal<String>, owner: String) -> Element {
    let mut error = use_signal(String::new);
    let parsed = toml::from_str::<Value>(&text()).unwrap_or_default();
    let mut sources = Vec::new();
    if let Ok(asset @ (Asset::Remote { .. } | Asset::Oci { .. })) =
        serde_json::from_value::<Asset>(parsed["initrd"].clone())
    {
        sources.push((None, "Initrd".to_owned(), asset));
    }
    for (index, drive) in parsed["drives"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Ok(asset @ (Asset::Remote { .. } | Asset::Oci { .. })) =
            serde_json::from_value::<Asset>(drive["asset"].clone())
        {
            sources.push((
                Some(index),
                format!("Drive {}", drive["id"].as_str().unwrap_or_default()),
                asset,
            ));
        }
    }
    rsx! {
        Notice { message: error() }
        for (index,label,asset) in sources {
            fieldset { legend { "{label} connection" }
                ResourceConnectionField { id: format!("storage-connection-{index:?}"), owner: owner.clone(), value: asset.connection().cloned(),
                    onchange: move |connection| match update_connection(&text(), index, connection) {Ok(value)=>text.set(value),Err(message)=>error.set(message)},
                }
            }
        }
    }
}

pub fn update_connection(
    text: &str,
    index: Option<usize>,
    connection: OutboundConnection,
) -> Result<String, String> {
    connection.validate().map_err(|error| error.to_string())?;
    let mut value: Value = toml::from_str(text).map_err(|error| error.to_string())?;
    let field = match index {
        Some(index) => value
            .get_mut("drives")
            .and_then(Value::as_array_mut)
            .and_then(|rows| rows.get_mut(index))
            .and_then(|row| row.get_mut("asset")),
        None => value.get_mut("initrd"),
    }
    .ok_or("The source changed; reopen its connection settings.")?;
    let mut asset: Asset =
        serde_json::from_value(field.clone()).map_err(|error| error.to_string())?;
    match &mut asset {
        Asset::Remote {
            connection: route, ..
        }
        | Asset::Oci {
            connection: route, ..
        } => *route = Some(connection),
        _ => return Err("This source has no outbound connection.".into()),
    }
    *field = serde_json::to_value(asset).map_err(|error| error.to_string())?;
    crate::spec::to_toml(&value)
}

pub fn ensure_new_connections(value: &mut Value, original: &Value) {
    fn ensure_asset(value: &mut Value, previous: &Value) {
        if matches!(value["kind"].as_str(), Some("remote" | "oci"))
            && value["connection"].is_null()
            && value["kind"] != previous["kind"]
        {
            value["connection"] = serde_json::json!(OutboundConnection::direct());
        }
    }
    if let Some(asset) = value.get_mut("initrd") {
        ensure_asset(asset, &original["initrd"]);
    }
    for drive in value
        .get_mut("drives")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let previous = original["drives"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["id"] == drive["id"])
            .cloned()
            .unwrap_or_default();
        ensure_asset(&mut drive["asset"], &previous["asset"]);
    }
}
