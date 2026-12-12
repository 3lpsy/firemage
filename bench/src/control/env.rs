use std::process::Command;

/// The fixed environment every child sees; nothing from the controller leaks into probes.
pub fn clean_environment() -> [(&'static str, &'static str); 5] {
    [
        (
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        ),
        ("LANG", "C.UTF-8"),
        ("LC_ALL", "C.UTF-8"),
        ("RUST_BACKTRACE", "1"),
        ("RUST_LOG", "warn"),
    ]
}

/// A command with only the clean environment.
pub fn clean(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.env_clear().envs(clean_environment());
    command
}
