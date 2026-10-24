/// `attachment` disposition for a user-chosen name: the quoted `filename` is the `fallback` token
/// (an ID or inode label) and `filename*` carries the name's last path segment percent-encoded,
/// so neither can inject headers or paths.
pub(crate) fn attachment(name: &str, fallback: &str) -> anyhow::Result<String> {
    anyhow::ensure!(name.len() <= 1024, "download filename is too long");
    anyhow::ensure!(
        !fallback.is_empty()
            && fallback
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "download fallback name must be letters, digits and dashes"
    );
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = if name.is_empty() || name == "." || name == ".." {
        fallback
    } else {
        name
    };
    let encoded = name
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect::<String>();
    Ok(format!(
        "attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn filenames_cannot_inject_headers_or_paths() {
        let value = super::attachment("../résult\r\n\".bin", "inode-12").unwrap();
        assert_eq!(
            value,
            "attachment; filename=\"inode-12\"; filename*=UTF-8''r%C3%A9sult%0D%0A%22.bin"
        );
        assert_eq!(
            super::attachment("..", "inode-2").unwrap(),
            "attachment; filename=\"inode-2\"; filename*=UTF-8''inode-2"
        );
        assert!(super::attachment(&"a".repeat(1025), "inode-2").is_err());
        assert!(super::attachment("a.txt", "x\"; filename=y").is_err());
    }
}
