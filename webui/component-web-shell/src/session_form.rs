//! What the New session dialog edits: a template copy split into program and argument rows.
use firemage_wire::{ShellSessionDefinition, WebTerminal};

pub const NAME_HINT: &str = "Lowercase letters, digits, '.', '_' and '-'.";

/// The editable launch: argv[0], one row per further argument, and optional cwd and user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchFields {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    /// Blank runs as the terminal's default user.
    pub user: String,
}

/// Start from choices as (value, label): the default shell (""), then configured, then added.
pub fn templates(
    terminal: &WebTerminal,
    added: &[ShellSessionDefinition],
) -> Vec<(String, String)> {
    let mut choices = vec![(String::new(), "Default shell".to_owned())];
    choices.extend(
        terminal
            .definitions(added)
            .into_iter()
            .map(|(source, session)| {
                let kind = match source {
                    firemage_wire::SessionSource::Configured => "configured",
                    firemage_wire::SessionSource::Added => "added",
                };
                let label = format!("{} ({kind})", session.name);
                (session.name, label)
            }),
    );
    choices
}

/// Fields copied from `from` ("" is the default shell). A user equal to the default stays
/// blank, so the session keeps following the terminal's default user.
pub fn fields_from(
    terminal: &WebTerminal,
    added: &[ShellSessionDefinition],
    from: &str,
) -> LaunchFields {
    let from = Some(from).filter(|from| !from.is_empty());
    let Ok(template) = terminal.template("", from, added) else {
        return LaunchFields::default();
    };
    let mut command = template.command.into_iter();
    LaunchFields {
        program: command.next().unwrap_or_default(),
        args: command.collect(),
        cwd: template.cwd.unwrap_or_default(),
        user: template
            .user
            .filter(|user| Some(user) != terminal.user.as_ref())
            .unwrap_or_default(),
    }
}

/// Why `name` cannot be used, checked as the user types; the server checks again.
pub fn name_problem(
    name: &str,
    terminal: &WebTerminal,
    added: &[ShellSessionDefinition],
) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    if name == firemage_guest_protocol::RESERVED_SESSION {
        return Some("main is reserved for the main process.".into());
    }
    if let Err(error) = firemage_guest_protocol::validate_session_name(name) {
        return Some(error.to_string());
    }
    terminal
        .definition(name, added)
        .map(|_| format!("A session named {name} already exists on this VM."))
}

/// The definition to add; blank argument rows are dropped, and argv never passes a shell.
pub fn definition(name: &str, fields: &LaunchFields) -> Result<ShellSessionDefinition, String> {
    let program = fields.program.trim();
    let args = fields.args.iter().filter(|arg| !arg.is_empty()).cloned();
    let blank = |value: &str| Some(value.trim().to_owned()).filter(|value| !value.is_empty());
    let session = ShellSessionDefinition {
        name: name.to_owned(),
        command: std::iter::once(program.to_owned()).chain(args).collect(),
        user: blank(&fields.user),
        cwd: blank(&fields.cwd),
    };
    session.validate().map_err(|error| error.to_string())?;
    Ok(session)
}

/// The collapsed launch options line: the argv as typed.
pub fn summary(fields: &LaunchFields) -> String {
    std::iter::once(fields.program.as_str())
        .chain(fields.args.iter().map(String::as_str))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests;
