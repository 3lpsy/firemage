use crate::args::Cli;
use clap::Parser;
use firemage_cli_support::inputs;

#[test]
fn userdata_asset_flag_names_an_alias_and_excludes_an_inline_script() {
    let args = inputs::VmArgs {
        name: Some("agent".into()),
        userdata_asset: Some("agent-init".into()),
        ..Default::default()
    };
    assert!(args.is_by_fields());
    let document: firemage_wire::VmConfigDocument =
        toml::from_str(&args.document().unwrap()).unwrap();
    assert_eq!(document.userdata_alias.as_deref(), Some("agent-init"));
    assert!(document.vm.userdata.is_none() && document.vm.userdata_asset.is_none());
    let asset = [
        "firemage",
        "vm",
        "create",
        "--name",
        "a",
        "--userdata-asset",
        "init",
    ];
    assert!(Cli::try_parse_from(asset).is_ok());
    let both = [&asset[..], &["--userdata", "init.sh"]].concat();
    assert!(Cli::try_parse_from(both).is_err());
}
