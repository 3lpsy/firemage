#![allow(unsafe_code)]
use crate::{
    control,
    plan::{self, Controller, Level, Observed, ParentPlan, PlanStep},
};
use anyhow::{Context, Result, bail};
use std::{
    ffi::CString,
    fs::File,
    io::{Read, Write},
    os::fd::AsRawFd,
    sync::Mutex,
};

static SETUP: Mutex<()> = Mutex::new(());

/// Read-only: the host changes `ensure_parent` would make for the absolute `parent`
/// (below `/sys/fs/cgroup`), or the error it would refuse with. Safe for diagnostics.
pub fn plan_parent(parent: &str, controllers: &[Controller]) -> Result<ParentPlan> {
    let relative = relative(parent)?;
    plan::ensure_unrelated(relative, &own_cgroup()?)?;
    plan::decide(&observe(relative)?, controllers)
}

/// Creates missing components of `parent` and enables `controllers` from the root down.
/// Idempotent, so running it before every worker launch heals a removed parent.
pub fn ensure_parent(parent: &str, controllers: &[Controller]) -> Result<()> {
    let _setup = SETUP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut result = Ok(());
    // Another process may create a component between planning and creating; plan again once.
    for _ in 0..2 {
        let plan = plan_parent(parent, controllers)?;
        if plan.is_ready() {
            return Ok(());
        }
        result = apply(relative(parent)?, &plan);
        if !result.as_ref().is_err_and(is_concurrent_create) {
            return result;
        }
    }
    result
}

fn relative(parent: &str) -> Result<&str> {
    let relative = parent
        .strip_prefix(control::ROOT)
        .and_then(|rest| rest.strip_prefix('/'))
        .context("cgroup parent must be inside /sys/fs/cgroup")?
        .trim_end_matches('/');
    control::ensure_relative(relative)?;
    Ok(relative)
}

/// The daemon's cgroup v2 path relative to the root; empty for the root or an unknown path.
fn own_cgroup() -> Result<String> {
    let value = std::fs::read_to_string("/proc/self/cgroup").context("read own cgroup")?;
    Ok(value
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .unwrap_or_default()
        .trim_matches('/')
        .to_owned())
}

/// Walks trusted components without changing them; everything after the first gap is missing.
fn observe(relative: &str) -> Result<Vec<Level>> {
    let mut directory = control::open_root()?;
    let mut levels = vec![Level::Root(read(&directory, control::ROOT.into(), false)?)];
    let mut path = control::ROOT.to_owned();
    let mut is_gap = false;
    for name in relative.split('/') {
        path = format!("{path}/{name}");
        if !is_gap {
            match control::open(
                &directory,
                &CString::new(name)?,
                libc::O_RDONLY | libc::O_DIRECTORY,
            ) {
                Ok(next) => {
                    levels.push(Level::Existing(read(&next, path.clone(), true)?));
                    directory = next;
                    continue;
                }
                Err(error) if is_missing(&error) => is_gap = true,
                Err(error) => return Err(error),
            }
        }
        levels.push(Level::Missing { path: path.clone() });
    }
    Ok(levels)
}

fn read(directory: &File, path: String, processes: bool) -> Result<Observed> {
    let has_processes = processes && {
        let mut byte = [0u8; 1];
        control::open(directory, c"cgroup.procs", libc::O_RDONLY)?.read(&mut byte)? > 0
    };
    Ok(Observed {
        available: plan::names(&control::text(directory, c"cgroup.controllers")?),
        enabled: plan::names(&control::text(directory, c"cgroup.subtree_control")?),
        has_processes,
        path,
    })
}

/// Runs the plan root first; a component that appears meanwhile is not adopted but re-planned.
fn apply(relative: &str, plan: &ParentPlan) -> Result<()> {
    let mut directory = control::open_root()?;
    let mut path = control::ROOT.to_owned();
    enable(&directory, &path, plan)?;
    for name in relative.split('/') {
        path = format!("{path}/{name}");
        let name = CString::new(name)?;
        let is_planned = plan
            .steps
            .contains(&PlanStep::Create { path: path.clone() });
        if is_planned && unsafe { libc::mkdirat(directory.as_raw_fd(), name.as_ptr(), 0o755) } != 0
        {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("create cgroup {path}"));
        }
        directory = control::open(&directory, &name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        enable(&directory, &path, plan)?;
    }
    Ok(())
}

fn enable(directory: &File, path: &str, plan: &ParentPlan) -> Result<()> {
    for step in &plan.steps {
        let PlanStep::Enable {
            path: target,
            controllers,
        } = step
        else {
            continue;
        };
        if target != path {
            continue;
        }
        let value: Vec<_> = controllers
            .iter()
            .map(|c| format!("+{}", c.name()))
            .collect();
        let value = value.join(" ");
        let mut control = control::open(directory, c"cgroup.subtree_control", libc::O_WRONLY)?;
        match control.write_all(value.as_bytes()) {
            Err(error) if error.raw_os_error() == Some(libc::EBUSY) => bail!(
                "cgroup {path} has processes, so its controllers cannot change; move them out or choose another cgroup_parent"
            ),
            result => result.with_context(|| format!("enable {value} at {path}"))?,
        }
    }
    Ok(())
}

fn is_concurrent_create(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::AlreadyExists)
}

fn is_missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}
