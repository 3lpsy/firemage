use std::collections::BTreeMap;

use firemage_wire::{
    EnvironmentValue, Run, RunDiskUsage, RunList, RunOverrides, RunState, ShellSession,
    ShellSessionConfig, ShellSessionDefinition, ShellSessionExit, ShellSessionState, TerminalState,
    TerminalStatus, WebTerminal,
};

use super::session::{CLOCK_SECS, DEMO_JOB_ID, DEMO_RUN_LATEST_ID, DEMO_RUN_OLDER_ID};

pub fn demo_job_runs() -> RunList {
    RunList {
        runs: vec![
            Run {
                id: DEMO_RUN_LATEST_ID.to_owned(),
                vm_id: DEMO_JOB_ID.to_owned(),
                number: 2,
                state: RunState::Stopped,
                exit_code: Some(0),
                error: None,
                started_at: CLOCK_SECS - 3_600,
                finished_at: Some(CLOCK_SECS - 3_420),
                overrides: Some(RunOverrides {
                    command: Some(vec![
                        "/usr/local/bin/check".to_owned(),
                        "--strict".to_owned(),
                    ]),
                    environment: Some(BTreeMap::from([(
                        "CHECK_MODE".to_owned(),
                        EnvironmentValue::Plain("nightly".to_owned()),
                    )])),
                    userdata: None,
                    metadata: None,
                    vcpus: Some(2),
                    memory_mib: Some(1024),
                    monitoring: None,
                }),
                disk_bytes: 512 * 1024 * 1024,
                disk_usage: Some(RunDiskUsage {
                    capacity_bytes: 1024 * 1024 * 1024,
                    allocated_bytes: 192 * 1024 * 1024,
                    used_bytes: Some(64 * 1024 * 1024),
                    shared_bytes: Some(128 * 1024 * 1024),
                }),
                network_rows: 8,
                network_bytes: 0,
            },
            Run {
                id: DEMO_RUN_OLDER_ID.to_owned(),
                vm_id: DEMO_JOB_ID.to_owned(),
                number: 1,
                state: RunState::Failed,
                exit_code: Some(1),
                error: Some("Guest workload exited with status 1".to_owned()),
                started_at: CLOCK_SECS - 86_400,
                finished_at: Some(CLOCK_SECS - 86_100),
                overrides: None,
                disk_bytes: 512 * 1024 * 1024,
                disk_usage: None,
                network_rows: 4,
                network_bytes: 0,
            },
        ],
    }
}

pub fn demo_web_terminal() -> WebTerminal {
    let mut terminal = WebTerminal {
        user: Some("worker".to_owned()),
        ..WebTerminal::default()
    };
    terminal.sessions.insert(
        "build-watch".to_owned(),
        ShellSessionConfig {
            command: Some(vec![
                "/bin/sh".to_owned(),
                "-lc".to_owned(),
                "tail -f /var/log/build.log".to_owned(),
            ]),
            user: Some("worker".to_owned()),
            cwd: Some("/workspace".to_owned()),
        },
    );
    terminal
}

pub fn demo_shell_sessions() -> Vec<ShellSession> {
    vec![ShellSession {
        name: "worker-shell".to_owned(),
        state: ShellSessionState::Exited,
        attached: false,
        rows: 24,
        cols: 80,
        started: (CLOCK_SECS - 900) as u64,
        program: "/bin/sh".to_owned(),
        user: Some("worker".to_owned()),
        exit: Some(ShellSessionExit {
            code: Some(0),
            signal: None,
        }),
    }]
}

pub fn demo_shell_added_sessions() -> Vec<ShellSessionDefinition> {
    vec![ShellSessionDefinition {
        name: "adhoc-debug".to_owned(),
        command: vec!["/bin/sh".to_owned(), "-i".to_owned()],
        user: Some("worker".to_owned()),
        cwd: Some("/workspace".to_owned()),
    }]
}

pub fn demo_terminal_status() -> TerminalStatus {
    TerminalStatus {
        state: TerminalState::Available,
    }
}
