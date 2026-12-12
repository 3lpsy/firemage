use firemage_trace_context::{note_peer, note_resends};

/// Names one hop for the download's closing line: the host only, since a path can name an
/// object key, and how many redirects came before it.
pub(crate) fn note_hop(url: &reqwest::Url, followed: usize) {
    if let Some(host) = url.host_str() {
        note_peer(host, None);
    }
    note_resends(u32::try_from(followed).unwrap_or(u32::MAX));
}
