use dioxus::prelude::*;
use firemage_webui_component_layout::{FormSection, SectionSpec};
use serde_json::Value;

pub const MACHINE: SectionSpec = SectionSpec::open("vm-section-machine", "Machine");
pub const STORAGE: SectionSpec = SectionSpec::open("vm-section-storage", "Image and disks");
pub const WORKLOAD: SectionSpec = SectionSpec::closed("vm-section-workload", "Workload");
pub const NETWORK: SectionSpec = SectionSpec::closed("vm-section-network", "Network");
pub const EGRESS: SectionSpec = SectionSpec::closed("vm-section-egress", "Egress");
pub const ENVIRONMENT: SectionSpec = SectionSpec::closed("vm-section-environment", "Environment");
pub const ATTACHMENTS: SectionSpec = SectionSpec::open("vm-section-attachments", "Attachments");
pub const MOUNTS: SectionSpec = SectionSpec::open("vm-section-mounts", "Mounts");
pub const VOLUMES: SectionSpec = SectionSpec::open("vm-section-volumes", "Volumes");
pub const SERVICES: SectionSpec = SectionSpec::open("vm-section-services", "Services");
pub const BOOT: SectionSpec = SectionSpec::closed("vm-section-boot", "Boot inputs");
pub const SECURITY: SectionSpec = SectionSpec::closed("vm-section-security", "Security limits");
pub const METADATA: SectionSpec = SectionSpec::closed("vm-section-metadata", "Metadata");
pub const TERMINAL: SectionSpec = SectionSpec::closed("vm-section-terminal", "Terminal");

pub const MEMORY_MANAGEMENT: SectionSpec =
    SectionSpec::closed("vm-section-memory-management", "Memory Management");
pub const GUEST_AGENT: SectionSpec = SectionSpec::closed("vm-section-guest-agent", "Guest agent");

pub const SECTIONS: &[SectionSpec] = &[
    MACHINE,
    MEMORY_MANAGEMENT,
    STORAGE,
    WORKLOAD,
    NETWORK,
    EGRESS,
    ENVIRONMENT,
    ATTACHMENTS,
    MOUNTS,
    VOLUMES,
    SERVICES,
    BOOT,
    SECURITY,
    METADATA,
    TERMINAL,
    GUEST_AGENT,
];

/// VM form section; a non-empty `field` adds its live-update hint above the fields.
#[component]
pub fn Section(
    spec: SectionSpec,
    summary: String,
    #[props(default)] disabled: bool,
    #[props(default)] vm: Value,
    #[props(default)] updates: Value,
    #[props(default)] field: String,
    #[props(default)] restart: bool,
    children: Element,
) -> Element {
    let hint = (!field.is_empty()).then(|| {
        rsx! { firemage_webui_component_controls::VmUpdateHint { vm, status: updates, field, restart } }
    });
    rsx! { FormSection { spec, summary, disabled, hint, {children} } }
}
