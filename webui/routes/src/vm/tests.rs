use super::*;
use crate::{VmPath, parse_vm_path, vm_tab_path};
#[test]
fn shell_paths_open_the_full_screen_shell_and_optionally_a_session() {
    let shell = |session: Option<&str>| VmPath::Shell {
        id: "worker".into(),
        session: session.map(Into::into),
    };
    assert_eq!(parse_vm_path("worker/shell"), shell(None));
    assert_eq!(parse_vm_path("worker/shell/claude"), shell(Some("claude")));
    assert_eq!(parse_vm_path("worker/shell/main"), shell(Some("main")));
    for invalid in ["worker/shell/", "worker/shell/a/b"] {
        assert_eq!(parse_vm_path(invalid), VmPath::Inventory, "{invalid}");
    }
    assert_eq!(
        parse_vm_path("worker/web-shell"),
        VmPath::Detail {
            id: "worker".into(),
            tab: VmTab::WebShell,
            run: None
        }
    );
}
#[test]
fn vm_paths_preserve_edit_create_and_every_tab() {
    assert_eq!(parse_vm_path(""), VmPath::Inventory);
    assert_eq!(parse_vm_path("new"), VmPath::Create);
    assert_eq!(parse_vm_path("worker/edit"), VmPath::Edit("worker".into()));
    assert_eq!(
        parse_vm_path("worker"),
        VmPath::Detail {
            id: "worker".into(),
            tab: VmTab::default(),
            run: None
        }
    );
    for tab in VmTab::ALL
        .into_iter()
        .flat_map(|tab| std::iter::once(tab).chain(tab.sub_tabs().iter().copied()))
    {
        assert_eq!(
            parse_vm_path(&format!("worker/{}", tab.slug())),
            VmPath::Detail {
                id: "worker".into(),
                tab,
                run: None
            }
        );
        assert_eq!(
            parse_vm_path(vm_tab_path("worker", tab, Some("run-1")).trim_start_matches("vms/")),
            VmPath::Detail {
                id: "worker".into(),
                tab,
                run: Some("run-1".into())
            }
        );
    }
    assert_eq!(
        parse_vm_path("worker/unknown"),
        VmPath::Detail {
            id: "worker".into(),
            tab: VmTab::default(),
            run: None
        }
    );
    assert_eq!(parse_vm_path("worker/serial/extra/more"), VmPath::Inventory);
    assert_eq!(parse_vm_path("worker/runs/"), VmPath::Inventory);
    assert_eq!(
        parse_vm_path("worker/runs/run-1/serial/x/y"),
        VmPath::Inventory
    );
}
#[test]
fn history_belongs_to_jobs_and_snapshots_to_persistent_vms() {
    assert_eq!(VmTab::from_slug("history"), VmTab::History);
    assert_eq!(VmTab::History.slug(), "history");
    assert!(VmTab::History.is_shown_for(true) && !VmTab::History.is_shown_for(false));
    assert!(VmTab::Snapshots.is_shown_for(false) && !VmTab::Snapshots.is_shown_for(true));
    for tab in VmTab::ALL {
        assert!(tab.is_shown_for(true) || tab.is_shown_for(false));
    }
    assert_eq!(
        parse_vm_path("worker/runs/run-1"),
        VmPath::Detail {
            id: "worker".into(),
            tab: VmTab::default(),
            run: Some("run-1".into())
        }
    );
}
#[test]
fn grouped_slugs_redirect_legacy_top_level_tabs() {
    assert_eq!(VmTab::default().slug(), "overview");
    assert_eq!(VmTab::from_slug("overview/resources"), VmTab::default());
    assert_eq!(
        VmTab::from_slug("advanced"),
        VmTab::Advanced(AdvancedTab::Metadata)
    );
    for (legacy, tab) in [
        ("configuration", VmTab::Overview(OverviewTab::Configuration)),
        ("isolation", VmTab::Overview(OverviewTab::Isolation)),
        ("security", VmTab::Overview(OverviewTab::Isolation)),
        ("metadata", VmTab::Advanced(AdvancedTab::Metadata)),
        ("attachments", VmTab::Storage(StorageTab::Attachments)),
        ("userdata", VmTab::Boot(BootTab::Userdata)),
        (
            "firecracker-logs",
            VmTab::Advanced(AdvancedTab::FirecrackerLogs),
        ),
    ] {
        assert_eq!(VmTab::from_slug(legacy), tab);
        assert_ne!(tab.slug(), legacy);
    }
    assert_eq!(VmTab::from_slug("serial"), VmTab::Logs(LogsTab::Serial));
    assert_eq!(VmTab::from_slug("logs"), VmTab::Logs(LogsTab::VmLogs));
    assert_eq!(VmTab::Logs(LogsTab::Serial).slug(), "logs/serial");
    assert_eq!(VmTab::from_slug("egress"), VmTab::Egress(EgressTab::Policy));
    assert_eq!(VmTab::from_slug("boot"), VmTab::Boot(BootTab::Userdata));
    assert_eq!(
        VmTab::from_slug("network"),
        VmTab::Network(NetworkTab::Flows)
    );
    assert_eq!(VmTab::Network(NetworkTab::Proxy).slug(), "network/proxy");
    assert_eq!(
        VmTab::from_slug("storage"),
        VmTab::Storage(StorageTab::Attachments)
    );
    assert_eq!(
        VmTab::Storage(StorageTab::Volumes).slug(),
        "storage/volumes"
    );
    assert_eq!(
        VmTab::from_slug("storage/root-disk"),
        VmTab::Storage(StorageTab::RootDisk)
    );
    assert_eq!(
        VmTab::from_slug("network/proxy"),
        VmTab::Network(NetworkTab::Proxy)
    );
    assert_eq!(
        VmTab::Overview(OverviewTab::Isolation).group(),
        VmTab::default()
    );
    assert_eq!(
        VmTab::Advanced(AdvancedTab::FirecrackerApi).group_label(),
        "Advanced"
    );
}
#[test]
fn a_route_query_keeps_the_tab_and_stays_out_of_the_path() {
    assert_eq!(
        parse_vm_path("worker/logs?level=warn&q=disk"),
        VmPath::Detail {
            id: "worker".into(),
            tab: VmTab::Logs(LogsTab::VmLogs),
            run: None
        }
    );
    assert_eq!(
        crate::split_route_query("/vms/worker/logs?level=warn"),
        ("vms/worker/logs", "level=warn")
    );
    assert_eq!(crate::split_route_query("vms/worker"), ("vms/worker", ""));
}
