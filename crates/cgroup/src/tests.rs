use super::*;
use std::collections::BTreeSet;

fn set(value: &str) -> BTreeSet<String> {
    value.split_whitespace().map(str::to_owned).collect()
}
fn seen(path: &str, available: &str, enabled: &str, has_processes: bool) -> Observed {
    Observed {
        path: path.into(),
        available: set(available),
        enabled: set(enabled),
        has_processes,
    }
}
fn root(enabled: &str) -> Level {
    Level::Root(seen(
        "/sys/fs/cgroup",
        "cpuset cpu io memory pids",
        enabled,
        false,
    ))
}
fn missing(path: &str) -> Level {
    Level::Missing { path: path.into() }
}
fn enable(path: &str, controllers: &[Controller]) -> PlanStep {
    PlanStep::Enable {
        path: path.into(),
        controllers: controllers.to_vec(),
    }
}

#[test]
fn root_and_created_levels_receive_only_the_missing_controllers() {
    let plan = decide(
        &[
            root("cpu"),
            missing("/sys/fs/cgroup/a"),
            missing("/sys/fs/cgroup/a/b"),
        ],
        &SERVICE_CONTROLLERS,
    )
    .unwrap();
    let all = [Controller::Cpu, Controller::Memory, Controller::Pids];
    assert_eq!(
        plan.steps,
        [
            enable("/sys/fs/cgroup", &[Controller::Memory, Controller::Pids]),
            PlanStep::Create {
                path: "/sys/fs/cgroup/a".into()
            },
            enable("/sys/fs/cgroup/a", &all),
            PlanStep::Create {
                path: "/sys/fs/cgroup/a/b".into()
            },
            enable("/sys/fs/cgroup/a/b", &all),
        ]
    );
    assert_eq!(
        plan.steps[0].to_string(),
        "enable +memory +pids at /sys/fs/cgroup"
    );
    let ready = [
        root("cpu memory pids"),
        Level::Existing(seen(
            "/sys/fs/cgroup/s",
            "cpu memory pids",
            "cpu memory pids",
            false,
        )),
    ];
    assert!(decide(&ready, &SERVICE_CONTROLLERS).unwrap().is_ready());
}

#[test]
fn an_empty_existing_parent_is_enabled_after_its_root() {
    let levels = [
        root("cpu"),
        Level::Existing(seen("/sys/fs/cgroup/s", "cpu", "", false)),
    ];
    let plan = decide(&levels, &SERVICE_CONTROLLERS).unwrap();
    assert_eq!(plan.steps.len(), 2);
    assert_eq!(
        plan.steps[1].to_string(),
        "enable +cpu +memory +pids at /sys/fs/cgroup/s"
    );
}

#[test]
fn existing_cgroups_that_systemd_or_processes_own_are_never_changed() {
    let intermediate = [
        root("cpu memory pids"),
        Level::Existing(seen("/sys/fs/cgroup/a", "cpu memory pids", "", false)),
        missing("/sys/fs/cgroup/a/b"),
    ];
    let busy = [
        root("cpu memory pids"),
        Level::Existing(seen("/sys/fs/cgroup/s", "cpu memory pids", "", true)),
    ];
    let unit = [
        root("cpu memory pids"),
        Level::Existing(seen("/sys/fs/cgroup/x.slice", "cpu memory pids", "", false)),
    ];
    for (levels, path) in [
        (&intermediate[..], "/sys/fs/cgroup/a;"),
        (&busy[..], "/sys/fs/cgroup/s;"),
        (&unit[..], "/sys/fs/cgroup/x.slice;"),
    ] {
        let error = decide(levels, &SERVICE_CONTROLLERS)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("does not change controllers") && error.contains(path),
            "{error}"
        );
    }
}

#[test]
fn a_controller_the_kernel_does_not_offer_is_named() {
    let levels = [
        Level::Root(seen("/sys/fs/cgroup", "cpu pids", "", false)),
        missing("/sys/fs/cgroup/s"),
    ];
    let error = decide(&levels, &SERVICE_CONTROLLERS)
        .unwrap_err()
        .to_string();
    assert_eq!(error, "cgroup /sys/fs/cgroup lacks controller memory");
}

#[test]
fn the_daemon_cgroup_and_its_relatives_are_refused() {
    let own = "system.slice/firemage.service";
    for parent in [
        "system.slice/firemage.service",
        "system.slice",
        "system.slice/firemage.service/w",
    ] {
        let error = ensure_unrelated(parent, own).unwrap_err().to_string();
        assert!(error.contains("overlaps Firemage's own cgroup"), "{error}");
    }
    for parent in ["firemage-services", "system.slice/firemage.serviceX"] {
        ensure_unrelated(parent, own).unwrap();
    }
    ensure_unrelated("firemage-services", "").unwrap();
}

#[test]
fn ordinary_directories_cannot_substitute_for_cgroup_controls() {
    let directory = tempfile::tempdir().unwrap();
    let file = std::fs::File::open(directory.path()).unwrap();
    assert!(ensure_trusted(&file).is_err());
    let missing = open(&file, c"missing", libc::O_RDONLY).unwrap_err();
    assert_eq!(
        missing.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::NotFound
    );
    for path in ["", "/a", "a/", "a//b", "a/../b", "a/b/c/d/e/f/g/h/i"] {
        assert!(ensure_relative(path).is_err(), "{path:?}");
    }
    assert!(plan_parent("/tmp/firemage", &SERVICE_CONTROLLERS).is_err());
}
