pub(super) fn base(base_url: &str) -> String {
    base_url.trim_end_matches('/').to_owned()
}

pub(super) fn join(base: &str, path: &str) -> String {
    if base.is_empty() {
        path.to_owned()
    } else {
        format!("{base}{path}")
    }
}
