use anyhow::{Result, bail};
use std::{collections::BTreeSet, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Controller {
    Cpu,
    Memory,
    Pids,
}
impl Controller {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Pids => "pids",
        }
    }
}

/// Controllers a service-map worker child needs for its limits.
pub const SERVICE_CONTROLLERS: [Controller; 3] =
    [Controller::Cpu, Controller::Memory, Controller::Pids];

/// What the walk observed at one cgroup, from the root down to the configured parent.
#[derive(Clone, Debug)]
pub enum Level {
    Root(Observed),
    Existing(Observed),
    /// Not present yet; setup creates it.
    Missing {
        path: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct Observed {
    pub path: String,
    /// `cgroup.controllers`: what this cgroup may enable for its children.
    pub available: BTreeSet<String>,
    /// `cgroup.subtree_control`: what it already enables.
    pub enabled: BTreeSet<String>,
    pub has_processes: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanStep {
    Create {
        path: String,
    },
    Enable {
        path: String,
        controllers: Vec<Controller>,
    },
}
impl fmt::Display for PlanStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create { path } => write!(f, "create {path}"),
            Self::Enable { path, controllers } => {
                let tokens: Vec<_> = controllers
                    .iter()
                    .map(|c| format!("+{}", c.name()))
                    .collect();
                write!(f, "enable {} at {path}", tokens.join(" "))
            }
        }
    }
}

/// Ordered host changes that make a parent usable; empty when it is already ready.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParentPlan {
    pub steps: Vec<PlanStep>,
}
impl ParentPlan {
    pub fn is_ready(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Decides the creates and controller writes for `levels` (root first, parent last).
/// Writes go only to the root, cgroups this setup creates, or an empty non-unit parent.
pub fn decide(levels: &[Level], required: &[Controller]) -> Result<ParentPlan> {
    let (mut steps, empty) = (Vec::new(), BTreeSet::new());
    let mut inherited = BTreeSet::new();
    for (index, level) in levels.iter().enumerate() {
        let is_parent = index + 1 == levels.len();
        let (path, mut available, enabled, writable) = match level {
            Level::Root(seen) => (&seen.path, seen.available.clone(), &seen.enabled, true),
            Level::Missing { path } => {
                steps.push(PlanStep::Create { path: path.clone() });
                (path, BTreeSet::new(), &empty, true)
            }
            Level::Existing(seen) => {
                let writable = is_parent && !seen.has_processes && !is_systemd_unit(&seen.path);
                (&seen.path, seen.available.clone(), &seen.enabled, writable)
            }
        };
        // Controllers the previous level enables become available here.
        available.extend(inherited.iter().cloned());
        let missing: Vec<_> = required
            .iter()
            .copied()
            .filter(|c| !enabled.contains(c.name()))
            .collect();
        if let Some(lacking) = missing.iter().find(|c| !available.contains(c.name())) {
            bail!("cgroup {path} lacks controller {}", lacking.name());
        }
        if !missing.is_empty() {
            if !writable {
                bail!(
                    "Firemage does not change controllers on existing cgroup {path}; enable cpu, memory and pids there or choose a top-level cgroup_parent"
                );
            }
            steps.push(PlanStep::Enable {
                path: path.clone(),
                controllers: missing.clone(),
            });
        }
        inherited = enabled.iter().cloned().collect();
        inherited.extend(missing.iter().map(|c| c.name().to_owned()));
    }
    Ok(ParentPlan { steps })
}

/// Refuses a parent that is the daemon's own cgroup or its ancestor or descendant.
/// Paths are relative to the hierarchy root; an empty `own` is the root itself.
pub fn ensure_unrelated(parent: &str, own: &str) -> Result<()> {
    let is_within = |inner: &str, outer: &str| {
        inner == outer
            || inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    if !own.is_empty() && (is_within(own, parent) || is_within(parent, own)) {
        bail!(
            "cgroup parent /sys/fs/cgroup/{parent} overlaps Firemage's own cgroup /sys/fs/cgroup/{own}; choose a top-level cgroup_parent"
        );
    }
    Ok(())
}

fn is_systemd_unit(path: &str) -> bool {
    [".service", ".scope", ".slice"]
        .iter()
        .any(|suffix| path.ends_with(suffix))
}

/// Parses a space-separated controller list.
pub(crate) fn names(value: &str) -> BTreeSet<String> {
    value.split_whitespace().map(str::to_owned).collect()
}
