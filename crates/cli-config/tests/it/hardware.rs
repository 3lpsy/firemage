use clap::Parser;

#[derive(Parser)]
struct Options {
    #[command(flatten)]
    server: firemage_cli_config::ServerArgs,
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
