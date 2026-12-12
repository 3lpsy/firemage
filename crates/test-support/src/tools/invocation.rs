use anyhow::Context;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, ExitCode, ExitStatus, Output, Stdio},
};

/// One call of a fake tool, invoked by its path; that directory holds the fixture state.
pub struct Invocation {
    pub root: PathBuf,
    pub tool: String,
    pub args: Vec<String>,
}

impl Invocation {
    pub fn new(path: &str, args: &[String]) -> anyhow::Result<Self> {
        let path = PathBuf::from(path);
        let tool = path.file_name().context("tool name")?.to_string_lossy();
        Ok(Self {
            tool: tool.into_owned(),
            root: path.parent().context("tool directory")?.into(),
            args: args.to_vec(),
        })
    }

    pub fn words(&self) -> Vec<&str> {
        self.args.iter().map(String::as_str).collect()
    }

    pub fn is_nft_script(&self) -> bool {
        self.tool == "nft" && self.words() == ["-f", "-"]
    }

    /// The script `nft -f -` reads from stdin; other calls take no input.
    pub fn script(&self) -> anyhow::Result<Option<String>> {
        if !self.is_nft_script() {
            return Ok(None);
        }
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        Ok(Some(text))
    }

    /// Appends `[tool, args, script]` to `commands.jsonl`, the log tests assert on.
    pub fn record(&self, script: Option<&str>) -> anyhow::Result<()> {
        self.append("commands.jsonl", &json!([self.tool, self.args, script]))
    }

    /// Appends one JSON line to `file` beside the tool in a single write.
    pub fn append(&self, file: &str, line: &Value) -> anyhow::Result<()> {
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join(file))?;
        log.write_all(format!("{line}\n").as_bytes())?;
        Ok(())
    }
}

/// Runs the host's real `program` with `input` on stdin and captures its output.
pub fn run(program: &str, args: &[String], input: Option<&str>) -> anyhow::Result<Output> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot start {program}"))?;
    if let Some(input) = input {
        child
            .stdin
            .take()
            .context("stdin")?
            .write_all(input.as_bytes())?;
    }
    Ok(child.wait_with_output()?)
}

/// Forwards a real tool's output and exit status as this tool's own.
pub fn forward(output: &Output, stdout: &[u8]) -> anyhow::Result<ExitCode> {
    std::io::stdout().write_all(stdout)?;
    std::io::stderr().write_all(&output.stderr)?;
    Ok(exit_code(output.status))
}

fn exit_code(status: ExitStatus) -> ExitCode {
    status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from)
}
