use crate::fields::Fields;
use crate::registry;
use dioxus::prelude::*;
use firemage_webui_component_web_shell::TerminalForm;
use firemage_webui_provider_api::text;
use serde_json::Value;

pub fn use_fields(initial: &Value) -> Fields {
    let name = use_signal(|| text(initial, "name"));
    let description = use_signal(|| text(initial, "description"));
    let mode = use_signal(|| {
        if initial["socket"].is_string() {
            "socket".into()
        } else {
            "managed".into()
        }
    });
    let isolation = use_signal(|| {
        initial["security"]["mode"]
            .as_str()
            .unwrap_or("jailed")
            .to_owned()
    });
    let socket = use_signal(|| text(initial, "socket"));
    let kernel = use_signal(|| {
        initial["kernel"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    });
    let source = use_signal(|| {
        initial["rootfs"]["kind"]
            .as_str()
            .unwrap_or("oci")
            .to_owned()
    });
    let rootfs = use_signal(|| {
        initial["rootfs"]["path"]
            .as_str()
            .or(initial["rootfs"]["url"].as_str())
            .or(initial["rootfs"]["image"].as_str())
            .unwrap_or_default()
            .to_owned()
    });
    let registry =
        use_signal(|| registry::RegistryForm::from_value(&initial["rootfs"]["registry"]));
    let connection = use_signal(|| {
        if initial["rootfs"].is_object() {
            serde_json::from_value(initial["rootfs"]["connection"].clone()).ok()
        } else {
            Some(firemage_wire::OutboundConnection::direct())
        }
    });
    let rootfs_sha = use_signal(|| text(&initial["rootfs"], "sha256"));
    let rootfs_size = use_signal(|| {
        initial["rootfs"]["size_mib"]
            .as_u64()
            .unwrap_or(2048)
            .to_string()
    });
    let kind = use_signal(|| kind_of(initial));
    let keep_latest = use_signal(|| optional_json(&initial["keep_latest"]));
    let command = use_signal(|| optional_json(&initial["workload"]["command"]));
    let terminal = use_signal(|| initial["terminal"].as_bool().unwrap_or(false));
    let web_terminal = use_signal(|| initial["web_terminal"].is_object());
    let shell_command = use_signal(|| optional_json(&initial["web_terminal"]["command"]));
    let shell_sessions = use_signal(|| TerminalForm::from_spec(initial));
    let metadata = use_signal(|| optional_json(&initial["metadata"]));
    let vcpus = use_signal(|| initial["vcpus"].as_u64().unwrap_or(1).to_string());
    let memory = use_signal(|| initial["memory_mib"].as_u64().unwrap_or(256).to_string());
    let network = use_signal(|| text(&initial["network"], "network"));
    let address = use_signal(|| text(&initial["network"], "address"));
    let address6 = use_signal(|| text(&initial["network"], "address6"));
    let mac = use_signal(|| {
        initial["network"]["mac"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    });
    let monitoring = use_signal(|| monitoring_of(initial));
    let userdata = use_signal(|| text(initial, "userdata"));
    let userdata_asset = use_signal(|| text(initial, "userdata_asset"));
    let userdata_asset_refresh = use_signal(|| {
        serde_json::from_value(initial["userdata_asset_refresh"].clone()).unwrap_or_default()
    });
    let userdata_from_asset = use_signal(|| initial["userdata_asset"].is_string());
    let boot_args = use_signal(|| {
        initial["boot_args"]
            .as_str()
            .unwrap_or("console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw")
            .to_owned()
    });
    let attachments = use_signal(|| firemage_webui_component_asset_attachments::from_spec(initial));
    let services = use_signal(|| firemage_webui_component_services::from_spec(initial));
    let mounts = use_signal(|| firemage_webui_component_mounts::from_spec(initial));
    let mount_init = use_signal(|| initial["mount_init"] == "managed-v1");
    let volumes = use_signal(|| firemage_webui_component_volumes::from_spec(initial));
    let guest_agent = use_signal(|| initial["guest_agent"] == true);
    let raw_usb = use_signal(|| false);
    let memory_reclaim = use_signal(|| initial["memory_management"]["reclaim"] == true);
    Fields {
        raw_usb,
        guest_agent,
        memory_reclaim,
        services,
        mounts,
        mount_init,
        volumes,
        name,
        description,
        mode,
        isolation,
        socket,
        kernel,
        source,
        rootfs,
        registry,
        connection,
        rootfs_sha,
        rootfs_size,
        kind,
        keep_latest,
        command,
        terminal,
        web_terminal,
        shell_command,
        shell_sessions,
        metadata,
        vcpus,
        memory,
        network,
        address,
        address6,
        mac,
        monitoring,
        userdata,
        userdata_asset,
        userdata_asset_refresh,
        userdata_from_asset,
        boot_args,
        attachments,
    }
}
impl Fields {
    pub fn form(self) -> crate::spec::Form {
        crate::spec::Form {
            name: (self.name)(),
            description: (self.description)(),
            mode: (self.mode)(),
            isolation: (self.isolation)(),
            socket: (self.socket)(),
            kernel: (self.kernel)(),
            source: (self.source)(),
            rootfs: (self.rootfs)(),
            registry: (self.registry)(),
            connection: (self.connection)(),
            rootfs_sha: (self.rootfs_sha)(),
            rootfs_size: (self.rootfs_size)(),
            kind: (self.kind)(),
            keep_latest: (self.keep_latest)(),
            command: (self.command)(),
            terminal: (self.terminal)(),
            web_terminal: (self.web_terminal)(),
            shell_command: (self.shell_command)(),
            shell_sessions: (self.shell_sessions)(),
            metadata: (self.metadata)(),
            vcpus: (self.vcpus)(),
            memory: (self.memory)(),
            network: (self.network)(),
            address: (self.address)(),
            address6: (self.address6)(),
            mac: (self.mac)(),
            monitoring: (self.monitoring)(),
            userdata: (self.userdata)(),
            userdata_asset: (self.userdata_asset)(),
            userdata_asset_refresh: (self.userdata_asset_refresh)(),
            userdata_from_asset: (self.userdata_from_asset)(),
            boot_args: (self.boot_args)(),
        }
    }
}

/// `off` unless `monitoring.network` is set; the level defaults to metadata like the wire type.
pub(crate) fn monitoring_of(value: &Value) -> String {
    let monitoring = &value["monitoring"];
    if monitoring["network"].as_bool().unwrap_or(false) {
        monitoring["level"]
            .as_str()
            .unwrap_or("metadata")
            .to_owned()
    } else {
        "off".into()
    }
}

pub(crate) fn optional_json(value: &Value) -> String {
    if value.is_null() {
        String::new()
    } else {
        serde_json::to_string_pretty(value).unwrap_or_default()
    }
}

/// Stored `kind`, else the legacy workload mode, else empty: the type then follows the image
/// source (managed OCI images are Jobs) until the user picks one.
pub(crate) fn kind_of(value: &Value) -> String {
    match value["kind"].as_str() {
        Some(kind) => kind.to_owned(),
        None => match value["workload"]["mode"].as_str() {
            Some("keep-alive" | "persistent") => "persistent".into(),
            Some("one-shot" | "job") => "job".into(),
            _ => String::new(),
        },
    }
}

/// Compare raw fields as well as section values so invalid input still protects a draft.
pub fn use_dirty(
    fields: Fields,
    base: Signal<Value>,
    toml: Signal<String>,
    advanced: Signal<bool>,
    pending: Signal<bool>,
    generated: Signal<String>,
) -> Memo<bool> {
    let snapshot = move || {
        (
            fields.form(),
            base(),
            (
                (fields.attachments)(),
                (fields.services)(),
                (fields.mounts)(),
                (fields.volumes)(),
            ),
            (
                (fields.mount_init)(),
                (fields.guest_agent)(),
                (fields.memory_reclaim)(),
            ),
        )
    };
    let original = use_hook(snapshot);
    use_memo(move || snapshot() != original || ((advanced() || pending()) && toml() != generated()))
}
