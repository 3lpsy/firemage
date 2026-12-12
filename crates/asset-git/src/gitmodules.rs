/// Inspect committed bytes before checkout can pass .gitmodules to libgit2's file config parser.
pub(crate) fn validate(contents: &[u8]) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(!contents.contains(&0), "invalid Git .gitmodules content");
    let contents = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(contents);
    for line in contents.split(|byte| *byte == b'\n') {
        let mut line = line.trim_ascii_start();
        while let Some(header) = line.strip_prefix(b"[") {
            let name = header
                .split(|byte| byte.is_ascii_whitespace() || matches!(byte, b'.' | b']'))
                .next()
                .unwrap_or_default();
            firemage_errors::ensure_valid!(
                !name.eq_ignore_ascii_case(b"include") && !name.eq_ignore_ascii_case(b"includeif"),
                "Git .gitmodules includes are not allowed"
            );
            let mut quoted = false;
            let mut escaped = false;
            let end = header.iter().position(|byte| {
                if escaped {
                    escaped = false;
                } else if quoted && *byte == b'\\' {
                    escaped = true;
                } else if *byte == b'"' {
                    quoted = !quoted;
                } else if !quoted && *byte == b']' {
                    return true;
                }
                false
            });
            let end =
                end.ok_or_else(|| firemage_errors::invalid!("invalid Git .gitmodules section"))?;
            // libgit2 accepts multiple sections on one line, including after a quoted subsection.
            line = header[end + 1..].trim_ascii_start();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
