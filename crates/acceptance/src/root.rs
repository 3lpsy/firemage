//! The root session: prepare the host once, run each requested case in a disjoint server session
//! across bounded worker threads, verify host cleanup and report every outcome on stdout.

use crate::cases::{self, CASES, LINK_PREFIX, PROBE};
use firemage_test_host::{
    cleanup,
    guest::GuestFile,
    host::{Host, HostInputs},
    lane::{Outcome, begin_root_session, is_stop_requested, report},
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    process::ExitCode,
    sync::Mutex,
    time::{Duration, Instant},
};

const MAX_WORKERS: usize = 4;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Arguments {
    pub firemage: PathBuf,
    pub guest: PathBuf,
    pub bundle_root: PathBuf,
    pub cases: Vec<String>,
    pub budget: Duration,
}

impl Arguments {
    pub(crate) fn parse(arguments: &[String]) -> Result<Self, String> {
        let [
            flag_host,
            host,
            flag_guest,
            guest,
            flag_bundle,
            bundle_root,
            flag_cases,
            cases,
            flag_budget,
            budget,
        ] = arguments
        else {
            return Err(
                "session --firemage PATH --guest PATH --bundle-root PATH --cases LIST --budget-seconds N"
                    .into(),
            );
        };
        let flags =
            [flag_host, flag_guest, flag_bundle, flag_cases, flag_budget].map(String::as_str);
        if flags
            != [
                "--firemage",
                "--guest",
                "--bundle-root",
                "--cases",
                "--budget-seconds",
            ]
        {
            return Err("session flags out of order".into());
        }
        let cases: Vec<String> = cases.split(',').map(str::to_owned).collect();
        let paths = [
            PathBuf::from(host),
            PathBuf::from(guest),
            PathBuf::from(bundle_root),
        ];
        if !paths
            .iter()
            .all(|path| firemage_test_host::lane::is_plain_absolute(path))
            || !cases.iter().all(|case| CASES.contains(&case.as_str()))
        {
            return Err("session needs absolute bundle paths and known cases".into());
        }
        let budget = budget.parse().map_err(|_| "the budget is whole seconds")?;
        let [firemage, guest, bundle_root] = paths;
        Ok(Self {
            firemage,
            guest,
            bundle_root,
            cases,
            budget: Duration::from_secs(budget),
        })
    }
}

pub fn run(arguments: &[String]) -> ExitCode {
    let arguments = match Arguments::parse(arguments) {
        Ok(arguments) => arguments,
        Err(error) => {
            eprintln!("firemage-acceptance: {error}");
            return ExitCode::from(2);
        }
    };
    if let Err(error) = begin_root_session(arguments.budget) {
        eprintln!("firemage-acceptance: {error:#}");
        return ExitCode::from(2);
    }
    let (outcomes, is_host_clean) = execute(&arguments);
    match report(outcomes, is_host_clean) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("firemage-acceptance: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn execute(arguments: &Arguments) -> (Vec<(String, Outcome)>, bool) {
    let not_run = Outcome {
        is_passed: false,
        is_cleaned: true,
    };
    let host = match std::env::current_exe()
        .map_err(anyhow::Error::from)
        .and_then(|probe| {
            Host::prepare(&HostInputs {
                tag: "acceptance",
                firemage: &arguments.firemage,
                guest_helper: &arguments.guest,
                version: env!("CARGO_PKG_VERSION"),
                guest_files: &[GuestFile {
                    source: probe,
                    destination: PROBE,
                    mode: 0o755,
                }],
            })
        }) {
        Ok(host) => host,
        Err(error) => {
            eprintln!("host preparation failed: {error:#}");
            let outcomes = arguments.cases.iter().map(|case| (case.clone(), not_run));
            return (outcomes.collect(), true);
        }
    };
    let slots = match (0..arguments.cases.len())
        .map(|index| host.slot(index as u32))
        .collect::<anyhow::Result<Vec<_>>>()
    {
        Ok(slots) => slots,
        Err(error) => {
            eprintln!("session slot allocation failed: {error:#}");
            let is_host_clean = host.close().is_ok();
            let outcomes = arguments.cases.iter().map(|case| (case.clone(), not_run));
            return (outcomes.collect(), is_host_clean);
        }
    };
    let queue = Mutex::new(VecDeque::from(execution_order(&arguments.cases)));
    let results = Mutex::new(vec![None; arguments.cases.len()]);
    let workers = worker_count(arguments.cases.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(index) = queue.lock().ok().and_then(|mut q| q.pop_front()) {
                    let case = &arguments.cases[index];
                    let outcome = if is_stop_requested() {
                        not_run
                    } else {
                        eprintln!("== {case} (start)");
                        let started = Instant::now();
                        let outcome = cases::run(&host, &arguments.bundle_root, case, slots[index]);
                        eprintln!(
                            "== {case}: {} in {} s",
                            match (outcome.is_passed, outcome.is_cleaned) {
                                (true, true) => "passed",
                                (_, false) => "failed, cleanup incomplete",
                                (false, true) => "failed",
                            },
                            started.elapsed().as_secs()
                        );
                        outcome
                    };
                    if let Ok(mut guard) = results.lock() {
                        guard[index] = Some(outcome);
                    }
                }
            });
        }
    });
    let outcomes = results
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .into_iter()
        .enumerate()
        .map(|(index, outcome)| (arguments.cases[index].clone(), outcome.unwrap_or(not_run)))
        .collect();
    let leftovers = cleanup::leftovers(&host, LINK_PREFIX);
    if !leftovers.is_empty() {
        eprintln!("host left behind: {}", leftovers.join(", "));
    }
    let is_host_clean = match host.close() {
        Ok(()) => leftovers.is_empty(),
        Err(error) => {
            eprintln!("host cleanup failed: {error:#}");
            false
        }
    };
    (outcomes, is_host_clean)
}

fn worker_count(cases: usize) -> usize {
    let available = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    available.clamp(1, MAX_WORKERS).min(cases.max(1))
}

/// Indices into `cases` ordered heaviest-first so short cases backfill beside long ones.
pub(crate) fn execution_order(cases: &[String]) -> Vec<usize> {
    let rank = |name: &str| match name {
        "network" => 0,
        "oci" => 1,
        "kernel-tests" => 2,
        "snapshots" => 3,
        "credentials" => 4,
        "mounts" => 5,
        "ssh" => 6,
        "services" => 7,
        "hardware" => 8,
        "shell" => 9,
        "lifecycle" => 10,
        "cli" => 11,
        "firecracker" => 12,
        _ => 13,
    };
    let mut indices: Vec<usize> = (0..cases.len()).collect();
    indices.sort_by_key(|&index| (rank(&cases[index]), index));
    indices
}
