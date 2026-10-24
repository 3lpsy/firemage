use std::process::ExitStatus;

/// `status` as std prints it. bwrap reports a sandboxed process killed by signal N as exit
/// code 128 + N, so such codes are annotated; `signal: N` means bwrap itself was killed.
pub fn describe_exit(status: &ExitStatus) -> String {
    match status.code() {
        Some(code @ 129..=192) => {
            format!(
                "{status} (sandboxed process killed by signal {})",
                code - 128
            )
        }
        _ => status.to_string(),
    }
}
