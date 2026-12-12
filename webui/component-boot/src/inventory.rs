use dioxus::prelude::*;
use firemage_webui_component_controls::{Pager, use_pagination};
use firemage_webui_provider_api::{get, text};
use serde_json::Value;

#[component]
pub(crate) fn BootFiles(vm: Value) -> Element {
    let assets = use_resource(|| async { get("/v1/assets").await });
    let alias = |id: &Value| {
        assets
            .read()
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(Value::as_array)
            .and_then(|rows| rows.iter().find(|row| &row["id"] == id))
            .and_then(|row| row["alias"].as_str())
            .unwrap_or("Library asset")
            .to_owned()
    };
    let pagination = use_pagination(text(&vm, "id"));
    let lengths = ["attachments", "secret_attachments", "files"]
        .map(|key| vm["spec"][key].as_array().map_or(0, Vec::len));
    let total: usize = lengths.iter().sum();
    let range = pagination.range(total);
    let has_files = ["files", "attachments", "secret_attachments"]
        .into_iter()
        .any(|key| {
            vm["spec"][key]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        });
    rsx! {
        if !has_files { p { class: "small muted", "No boot files configured." } } else {
            div { class: "table-scroll",
                table { class: "compact-table boot-files-table",
                    thead { tr { th { "Source" } th { "Guest destination" } th { "UID:GID" } th { "Mode" } } }
                    tbody {
                        for attachment in vm["spec"]["attachments"].as_array().into_iter().flatten().enumerate().filter(|(index, _)| range.contains(index)).map(|(_, row)| row) {
                            tr { td { "{alias(&attachment[\"asset_id\"])}" }
                                td { code { r#"{text(attachment, "destination")}"# } }
                                td { code { "{attachment[\"uid\"].as_u64().unwrap_or(0)}:{attachment[\"gid\"].as_u64().unwrap_or(0)}" } }
                                td { code { {format!("{:04o}", attachment["mode"].as_u64().unwrap_or(420))} } }
                            }
                        }
                        for secret in vm["spec"]["secret_attachments"].as_array().into_iter().flatten().enumerate().filter(|(index, _)| range.contains(&(index + lengths[0]))).map(|(_, row)| row) {
                            tr { td { span { class: "purple", "Secret: {secret[\"secret\"].as_str().unwrap_or_default()}" } }
                                td { code { r#"{text(secret, "destination")}"# } }
                                td { code { "{secret[\"uid\"].as_u64().unwrap_or(0)}:{secret[\"gid\"].as_u64().unwrap_or(0)}" } }
                                td { code { {format!("{:04o}", secret["mode"].as_u64().unwrap_or(384))} } }
                            }
                        }
                        for file in vm["spec"]["files"].as_array().into_iter().flatten().enumerate().filter(|(index, _)| range.contains(&(index + lengths[0] + lengths[1]))).map(|(_, row)| row) {
                            tr { td { code { r#"{text(file, "path")}"# } }
                                td { code { {file["destination"].as_str().unwrap_or("Kept on seed disk")} } }
                                td { code { "{file[\"uid\"].as_u64().unwrap_or(0)}:{file[\"gid\"].as_u64().unwrap_or(0)}" } }
                                td { code { {format!("{:04o}", file["mode"].as_u64().unwrap_or(420))} } }
                            }
                        }
                    }
                }
                Pager { pagination, total, label: "Boot file pages" }
            }
        }
    }
}
