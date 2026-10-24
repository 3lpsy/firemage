/// A server from before named sessions refuses the `session` field (422) or the route (405);
/// one from before `vm attach` refuses the `main` field. `field` is the new field sent, if any.
pub(crate) fn too_old(error: anyhow::Error, field: Option<&str>) -> anyhow::Error {
    let text = error.to_string();
    let is_refused = |name: &str| {
        field == Some(name) && text.starts_with("Firemage HTTP 422") && text.contains(name)
    };
    if is_refused("main") {
        return anyhow::anyhow!("this Firemage server predates vm attach; upgrade it");
    }
    if text.starts_with("Firemage HTTP 405") || is_refused("session") {
        return anyhow::anyhow!("this Firemage server predates named shell sessions; upgrade it");
    }
    error
}

/// Mirrors the server's ticket format so nothing else reaches the protocol header.
pub(super) fn is_ticket(ticket: &str) -> bool {
    ticket.len() == 73
        && ticket.starts_with("fm_shell_")
        && ticket[9..].bytes().all(|byte| byte.is_ascii_hexdigit())
}
