use super::detach::InterruptMode;
use firemage_client::DetachReason;

/// How a shell session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The guest reported the process status.
    Exited {
        code: Option<i32>,
        signal: Option<i32>,
    },
    /// The CLI itself received this signal and closed the session.
    Signal(i32),
    /// A named session's attachment ended; the session keeps running.
    Detached(DetachReason),
}

/// Exit status for Firemage-side failures, following ssh.
pub const FAILURE: i32 = 255;

impl Outcome {
    /// The guest code, `128 + n` for a signal, and 255 when the guest gave neither. Guest values
    /// are untrusted: a code outside 0-255 or a signal outside 1-127 also gives 255. A requested
    /// detach is 0; losing the attachment otherwise is 255.
    pub fn exit_code(&self) -> i32 {
        match *self {
            Self::Exited {
                code: Some(code), ..
            } if (0..=255).contains(&code) => code,
            Self::Exited {
                code: None,
                signal: Some(signal),
            }
            | Self::Signal(signal)
                if (1..=127).contains(&signal) =>
            {
                128 + signal
            }
            Self::Detached(DetachReason::Requested) => 0,
            _ => FAILURE,
        }
    }
}

/// Server and guest text is untrusted: controls other than newline become `?` before printing.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() && c != '\n' { '?' } else { c })
        .collect()
}

/// What a persistent attachment reached, for the texts printed when it ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    Named(String),
    /// The main workload; a Job's run ends with it.
    Main {
        is_job: bool,
    },
}

impl Label {
    fn reattach(&self, vm: &str) -> String {
        match self {
            Self::Named(name) => format!("reattach with `firemage vm shell {vm} --session {name}`"),
            Self::Main { .. } => format!("reattach with `firemage vm attach {vm}`"),
        }
    }

    fn subject(&self) -> String {
        match self {
            Self::Named(name) => format!("session {name}"),
            Self::Main { .. } => "the main process".into(),
        }
    }
}

pub fn attach_hint(vm: &str, label: &Label, interrupt: InterruptMode) -> String {
    let keys = match interrupt {
        InterruptMode::Detach => "Ctrl+C detaches; ctrl-p,ctrl-c sends Ctrl+C",
        InterruptMode::Forward => "Ctrl+C goes to the program",
    };
    let stop = match label {
        Label::Named(name) => format!("`firemage vm session kill {vm} {name}` ends the session"),
        Label::Main { .. } => format!("`firemage vm stop {vm}` stops the VM"),
    };
    printable(&format!("[{keys}; {stop}]"))
}

/// What to print once the terminal is restored.
pub fn report(outcome: &Outcome, vm: &str, label: &Label) -> String {
    let reattach = label.reattach(vm);
    let subject = label.subject();
    let text = match outcome {
        Outcome::Detached(DetachReason::Requested) => {
            let marker = match label {
                Label::Named(name) => format!("[detached from {name}]"),
                Label::Main { .. } => "[detached from the main process]".into(),
            };
            format!("{marker}\n{reattach}")
        }
        Outcome::Signal(_) => match label {
            Label::Named(name) => format!("[detached from {name}]"),
            Label::Main { .. } => "[detached from the main process]".into(),
        },
        Outcome::Detached(DetachReason::TakenOver) => {
            format!("[{subject} was taken over by another client; {reattach}]")
        }
        Outcome::Detached(DetachReason::Slow) => {
            format!("[fell behind the output of {subject}; {reattach}]")
        }
        Outcome::Exited { code, signal } => {
            let status = match (code, signal) {
                (Some(code), _) => format!("code {code}"),
                (None, Some(signal)) => format!("signal {signal}"),
                (None, None) => "unknown status".into(),
            };
            match label {
                Label::Named(name) => {
                    format!(
                        "[session {name} exited ({status}) and was removed; run again to start it]"
                    )
                }
                Label::Main { is_job: false } => {
                    format!("[main process exited ({status}); the VM keeps running]")
                }
                Label::Main { is_job: true } => {
                    format!("[main process exited ({status}); the run is finishing]")
                }
            }
        }
    };
    printable(&text)
}

/// Printed after the connection fails: the session is probably still there.
pub fn lost(vm: &str, label: &Label) -> String {
    let text = match label {
        Label::Main { is_job: true } => format!(
            "[connection lost; the run may have finished; see `firemage vm wait {vm} --exit-code`]"
        ),
        _ => format!(
            "[connection lost; {} is still running unless the VM stopped; {}]",
            label.subject(),
            label.reattach(vm)
        ),
    };
    printable(&text)
}
