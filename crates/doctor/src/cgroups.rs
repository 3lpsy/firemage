use crate::{Check, Scope};
use firemage_cgroup::{SERVICE_CONTROLLERS, plan_parent};
use firemage_config::Server;

const ROOT_CONTROLLERS: &str = "/sys/fs/cgroup/cgroup.controllers";

/// The jailer writes cpu.max, memory.max and pids.max and enables those controllers down the
/// parent chain itself, so the root hierarchy only has to offer them.
pub(crate) fn controllers(scope: &Scope) -> Check {
    if !scope.jailed {
        return Check::skip("cgroup-controllers", "only jailed VMs need it");
    }
    let text = match std::fs::read_to_string(ROOT_CONTROLLERS) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Check::skip(
                "cgroup-controllers",
                "cgroup v2 is not mounted; see cgroup2",
            );
        }
        Err(error) => {
            return Check::fail("cgroup-controllers", format!("{ROOT_CONTROLLERS}: {error}"));
        }
    };
    controllers_row(&text)
}

pub(crate) fn controllers_row(text: &str) -> Check {
    let available: Vec<_> = text.split_whitespace().collect();
    let missing: Vec<_> = ["cpu", "memory", "pids"]
        .into_iter()
        .filter(|controller| !available.contains(controller))
        .collect();
    if missing.is_empty() {
        return Check::ok(
            "cgroup-controllers",
            format!("{ROOT_CONTROLLERS} offers cpu, memory and pids"),
        );
    }
    Check::fail(
        "cgroup-controllers",
        format!("{} missing from {ROOT_CONTROLLERS}; the jailer sets cpu.max, memory.max and pids.max", missing.join(", ")),
    )
    .with_fix("the kernel lacks the controller or a cgroup v1 hierarchy holds it; enable it in the kernel or boot with cgroup_no_v1=all")
}

/// Service-map workers run in the resolved parent, set or not `require_cgroup`; the
/// read-only planner reports what worker setup will change there, or why it would refuse.
pub(crate) fn service_map(config: &Server) -> Check {
    let policy = config.service_map_policy();
    if !policy.enabled {
        return Check::skip("service-map-cgroup", "service maps are disabled");
    }
    let Some(parent) = policy.worker_limits.cgroup_parent.as_deref() else {
        return Check::skip(
            "service-map-cgroup",
            "no worker cgroup parent and worker_limits.require_cgroup is off",
        );
    };
    match plan_parent(parent, &SERVICE_CONTROLLERS) {
        Ok(plan) if plan.is_ready() => Check::ok("service-map-cgroup", format!("{parent} is ready")),
        Ok(plan) => {
            let steps: Vec<_> = plan.steps.iter().map(ToString::to_string).collect();
            Check::ok("service-map-cgroup", format!("worker setup will {}", steps.join("; ")))
        }
        Err(error) => Check::fail("service-map-cgroup", format!("{error:#}"))
            .with_fix("choose a top-level worker_limits.cgroup_parent without processes, or enable cpu, memory and pids on it"),
    }
}
