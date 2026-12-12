//! The candidate CLI pointed at the session server with the operator's token.

use super::Session;
use anyhow::Context;
use serde_json::Value;
use std::{
    process::{Command, Output},
    time::Duration,
};

const CLI_TIMEOUT: Duration = Duration::from_secs(300);

impl Session<'_> {
    /// `firemage ARGS` with the server URL, its CA and the session token in the environment.
    pub fn cli_command(&self, arguments: &[&str]) -> anyhow::Result<Command> {
        let mut command = self.command();
        command
            .env("FIREMAGE_URL", self.base())
            .env("FIREMAGE_CA_CERT", &self.certificate)
            .env(
                "FIREMAGE_AUTHTOKEN",
                self.api()?.token().context("no session token")?,
            )
            .args(arguments);
        Ok(command)
    }

    /// Runs the CLI and returns its output whatever the exit status.
    pub fn cli(&self, arguments: &[&str]) -> anyhow::Result<Output> {
        crate::process::output(&mut self.cli_command(arguments)?, CLI_TIMEOUT)
    }

    /// As [`Session::cli`] with `input` on stdin, for `--stdin` and `--password-stdin`.
    pub fn cli_with_input(&self, arguments: &[&str], input: &[u8]) -> anyhow::Result<Output> {
        crate::process::output_with_input(&mut self.cli_command(arguments)?, input, CLI_TIMEOUT)
    }

    /// Runs the CLI, requires success and parses its JSON stdout.
    pub fn cli_json(&self, arguments: &[&str]) -> anyhow::Result<Value> {
        let output = self.cli(arguments)?;
        crate::process::ensure_success(&format!("firemage {}", arguments.join(" ")), &output)?;
        serde_json::from_slice(&output.stdout)
            .with_context(|| format!("firemage {} printed no JSON", arguments.join(" ")))
    }

    /// `firemage direct -d DATA ARGS` on a separate data directory with optional stdin. The
    /// session's `FIREMAGE_*` server settings are replaced by `settings` alone.
    pub fn direct(
        &self,
        data: &std::path::Path,
        settings: &[(&str, &str)],
        arguments: &[&str],
        input: Option<&[u8]>,
    ) -> anyhow::Result<Output> {
        let mut command = self.command();
        for (key, _) in self
            .env
            .iter()
            .filter(|(key, _)| key.starts_with("FIREMAGE_"))
        {
            command.env_remove(key);
        }
        command.envs(settings.iter().copied());
        command.arg("direct").arg("-d").arg(data).args(arguments);
        match input {
            Some(input) => crate::process::output_with_input(&mut command, input, CLI_TIMEOUT),
            None => crate::process::output(&mut command, CLI_TIMEOUT),
        }
    }
}
