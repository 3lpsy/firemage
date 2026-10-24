use clap::Parser;
use firemage_config::{Config, Server};

#[derive(Parser)]
struct Options {
    #[command(flatten)]
    server: Server,
}

const CANONICAL: &str = r#"[server.hardware]
uid = 1000
gid = 1000
[server.hardware.raw_usb]
enabled = true
[server.hardware.usbmuxd]
socket = "/run/usbmuxd"
peer_uid = 0
[server.hardware.bluetooth]
socket = "/run/dbus/system_bus_socket"
peer_uid = 0
adapters = ["12:34:56:78:9A:BC"]
"#;

fn legacy() -> String {
    CANONICAL
        .replace("hardware.raw_usb]", "hardware.usbip]")
        .replace("hardware.usbmuxd]", "hardware.usb]")
}

#[test]
fn hardware_is_optional_host_only_and_round_trips() {
    assert!(Server::default().hardware.is_none());
    let config: Config = toml::from_str(CANONICAL).unwrap();
    config.server.validate().unwrap();
    let saved = toml::to_string(&config).unwrap();
    assert!(
        saved.contains("[server.hardware.raw_usb]") && saved.contains("[server.hardware.usbmuxd]")
    );
    let saved: Config = toml::from_str(&saved).unwrap();
    assert_eq!(saved.server.hardware.unwrap().uid, 1000);
    let invalid: Config = toml::from_str(&CANONICAL.replace("uid = 1000", "uid = 0")).unwrap();
    assert!(invalid.server.validate().is_err());
}

#[test]
fn legacy_table_names_load_and_save_canonically() {
    let canonical: Config = toml::from_str(CANONICAL).unwrap();
    let config: Config = toml::from_str(&legacy()).unwrap();
    let hardware = config.server.hardware.as_ref().unwrap();
    assert!(
        hardware.raw_usb.as_ref().unwrap().enabled
            && hardware.usbmuxd_endpoint(&Default::default()).is_some()
    );
    assert_eq!(
        toml::to_string(&config).unwrap(),
        toml::to_string(&canonical).unwrap()
    );
    let both =
        format!("{CANONICAL}[server.hardware.usb]\nsocket = \"/run/usbmuxd\"\npeer_uid = 0\n");
    let error = toml::from_str::<Config>(&both).unwrap_err();
    assert!(error.to_string().contains("duplicate"), "{error}");
}

#[test]
fn legacy_json_hardware_settings_parse_through_the_cli() {
    let legacy = r#"{"uid":1000,"gid":1000,"usbip":{"enabled":true},"usb":{"socket":"/run/usbmuxd","peer_uid":0}}"#;
    let options = Options::try_parse_from(["firemage", "--hardware", legacy]).unwrap();
    let hardware = options.server.hardware.unwrap();
    assert!(hardware.raw_usb.unwrap().enabled && hardware.usbmuxd.is_some());
    let both = legacy.replace(
        r#""usbip""#,
        r#""usbmuxd":{"socket":"/run/usbmuxd","peer_uid":0},"usbip""#,
    );
    assert!(Options::try_parse_from(["firemage", "--hardware", &both]).is_err());
}

#[test]
fn omitted_sockets_peers_and_adapters_default_and_explicit_values_lock() {
    let text = "[server.hardware]\nuid = 1000\ngid = 1000\n[server.hardware.usbmuxd]\n[server.hardware.bluetooth]\n";
    let config: Config = toml::from_str(text).unwrap();
    config.server.validate().unwrap();
    let hardware = config.server.hardware.as_ref().unwrap();
    let reserved = config.server.reserved_peers();
    let usbmuxd = hardware.usbmuxd_endpoint(&reserved).unwrap();
    let bluetooth = hardware.bluetooth_endpoint(&reserved).unwrap();
    assert_eq!(usbmuxd.path, std::path::Path::new("/run/usbmuxd"));
    assert_eq!(
        bluetooth.path,
        std::path::Path::new("/run/dbus/system_bus_socket")
    );
    assert!(usbmuxd.peer_uid.is_none() && hardware.bluetooth.as_ref().unwrap().adapters.is_none());
    let saved = toml::to_string(&config).unwrap();
    assert!(
        !saved.contains("peer_uid") && !saved.contains("adapters"),
        "{saved}"
    );
    let locked: Config = toml::from_str(CANONICAL).unwrap();
    let locked = locked.server.hardware.unwrap();
    assert_eq!(
        locked.usbmuxd_endpoint(&reserved).unwrap().peer_uid,
        Some(0)
    );
    let empty = format!("{text}adapters = []\n");
    let error = toml::from_str::<Config>(&empty)
        .unwrap()
        .server
        .validate()
        .unwrap_err();
    assert!(error.to_string().contains("omit adapters"), "{error}");
}

#[test]
fn discovery_reserves_the_service_worker_and_jailer_identities() {
    let config: Config = toml::from_str(
        "[server]\njailer_uid_base = 100000\njailer_uid_count = 8\n[server.service_map_policy]\nworker_uid = 65534\n",
    )
    .unwrap();
    let reserved = config.server.reserved_peers();
    assert!(reserved.is_reserved(65534) && reserved.is_reserved(100_007));
    assert!(!reserved.is_reserved(100_008) && !reserved.is_reserved(0));
}
