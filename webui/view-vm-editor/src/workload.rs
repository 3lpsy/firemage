use crate::fields::Fields;
use dioxus::prelude::*;
use firemage_webui_component_code::{CodeEditor, Syntax};

#[component]
pub fn Workload(fields: Fields) -> Element {
    let Fields { command, .. } = fields;
    rsx! {
        if (fields.mode)() == "managed" && (fields.source)() == "oci" {
            CodeEditor { label: "Command arguments (JSON array, optional)", id: "vm-workload-command", value: command, syntax: Syntax::Json, rows: 4 }
            p { class: "small muted", r#"Leave blank to use the image command. For a shell script use ["/bin/sh", "-lc", "your script"]. A Job stops when the command exits; a Persistent VM records the exit status and keeps running."# }
        } else {
            p { class: "small muted", "Workload controls require a managed OCI image. Other guests manage their own startup and shutdown." }
        }
    }
}
