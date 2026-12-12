use super::{
    ShellArgs,
    detach::{DetachKeys, DetachMatcher, InterruptMode},
    outcome::{FAILURE, Label, attach_hint, lost, printable, report},
    pump,
    terminal::{RawTerminal, ensure_interactive, window_size},
};
use firemage_cli_support::backend::Backend;
use firemage_cli_support::resolve;
use firemage_wire::{ShellAttachRequest, ShellTarget};
use std::io::IsTerminal;

/// What `vm shell` or `vm attach` connects to; the terminal size is added on connect.
pub struct Plan {
    pub vm: String,
    pub request: ShellAttachRequest,
    pub detach: Option<DetachKeys>,
    pub interrupt: InterruptMode,
    /// `--user` or a command was given, which an existing session ignores.
    pub is_override: bool,
}

/// Runs the shell and exits with its status; every Firemage-side failure exits 255.
pub async fn run(backend: &Backend, args: ShellArgs) -> anyhow::Result<()> {
    let plan = args.plan();
    run_plan(backend, "vm shell", plan).await
}

/// Connects `plan` and exits with the session's status, 0 on a requested detach.
pub async fn run_plan(
    backend: &Backend,
    verb: &str,
    plan: anyhow::Result<Plan>,
) -> anyhow::Result<()> {
    let code = match async { session(backend, verb, plan?).await }.await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Error: {}", printable(&format!("{error:#}")));
            FAILURE
        }
    };
    std::process::exit(code)
}

async fn session(backend: &Backend, verb: &str, plan: Plan) -> anyhow::Result<i32> {
    let client = backend.remote_only(verb)?;
    ensure_interactive(std::io::stdin().is_terminal())?;
    let detach = DetachMatcher::new(plan.detach, plan.interrupt);
    // The size travels in the ticket request; the pump sends a change made before raw mode.
    let size = window_size();
    let request = ShellAttachRequest {
        rows: Some(size.0),
        cols: Some(size.1),
        ..plan.request
    };
    let vm = resolve::vm(backend, &plan.vm).await?;
    let label = match request.target() {
        ShellTarget::Ephemeral => None,
        ShellTarget::Named(name) => Some(Label::Named(name)),
        ShellTarget::Main => Some(Label::Main {
            is_job: backend.vm(&vm).await?.spec.kind().is_job(),
        }),
    };
    let mut channel = match client.shell_channel(&vm, &request).await {
        Ok(channel) => channel,
        Err(error) if error.to_string().contains("has not started yet") => {
            let hint = format!(
                "follow setup and userdata with `firemage vm logs {} --follow`",
                plan.vm
            );
            return Err(error.context(hint));
        }
        Err(error) => return Err(error),
    };
    if let Some(Label::Named(name)) = &label
        && !channel.is_created()
        && plan.is_override
    {
        let note = format!("session {name} already exists; --user and the command are ignored");
        eprintln!("{}", printable(&note));
    }
    if let Some(label) = &label {
        eprintln!("{}", attach_hint(&plan.vm, label, plan.interrupt));
    }
    // Installed after connecting so Ctrl-C still aborts a slow connect in cooked mode.
    let mut signals = pump::Signals::install()?;
    let terminal = RawTerminal::enter()?;
    let result = async {
        // Only a change since the request is sent; a session may already have ended by now.
        let (rows, cols) = window_size();
        if (rows, cols) != size {
            channel.resize(rows, cols)?;
        }
        pump::run(&mut channel, &mut signals, detach).await
    }
    .await;
    terminal.restore();
    let Some(label) = label else {
        return Ok(result?.exit_code());
    };
    match result {
        Ok(outcome) => {
            eprintln!("{}", report(&outcome, &plan.vm, &label));
            Ok(outcome.exit_code())
        }
        Err(error) => {
            eprintln!("Error: {}", printable(&format!("{error:#}")));
            eprintln!("{}", lost(&plan.vm, &label));
            Ok(FAILURE)
        }
    }
}
