use dioxus::prelude::*;
use firemage_mount_types::{
    MountDiagnostics, MountFileIssue, ScanIssueCode, SyncActivity, SyncPhase,
};
use firemage_webui_component_controls::{Icon, size};
use firemage_webui_provider_api::timestamp;

pub fn is_issue_status(label: &str) -> bool {
    matches!(
        label,
        "Needs attention" | "Unavailable" | "Stale" | "Reconnecting" | "Retrying"
    )
}
pub fn is_issue_active(diagnostics: Option<&MountDiagnostics>) -> bool {
    diagnostics.is_some_and(|value| {
        value.current.error.is_some()
            || value.current.issues_truncated
            || !active_file_issues(value).is_empty()
    })
}

fn active_file_issues(value: &MountDiagnostics) -> Vec<(&MountFileIssue, u64)> {
    let mut files: Vec<_> = value
        .retained
        .iter()
        .filter(|issue| issue.resolved_at_ms.is_none())
        .map(|issue| (&issue.issue, issue.last_seen_ms))
        .collect();
    for issue in &value.current.issues {
        if !files.iter().any(|(existing, _)| *existing == issue) {
            files.push((issue, value.current.observed_at_ms));
        }
    }
    files
}

fn issue_label(code: ScanIssueCode) -> &'static str {
    match code {
        ScanIssueCode::Changed => "Retrying automatically",
        ScanIssueCode::UnsupportedType => "Skipped",
        _ => "Needs attention",
    }
}
pub fn progress_label(label: &str, activity: Option<&SyncActivity>) -> String {
    if label != "Syncing" {
        return label.to_owned();
    }
    match activity.and_then(|value| {
        value
            .operations_total
            .filter(|total| *total > 0)
            .map(|total| (value, total))
    }) {
        Some((value, total)) => {
            let operations = value.operations_completed.saturating_mul(100) / total;
            let progress = if let Some(staged) = value
                .metrics
                .staging_bytes_ready
                .saturating_mul(50)
                .checked_div(value.metrics.staging_bytes_total)
            {
                match value.phase {
                    SyncPhase::Staging | SyncPhase::Applying | SyncPhase::Committing => {
                        staged.min(50) + operations.min(100) / 2
                    }
                    SyncPhase::Complete => 100,
                    _ => 0,
                }
            } else {
                operations
            };
            let percentage = progress.min(if value.phase == SyncPhase::Complete {
                100
            } else {
                99
            });
            format!("Syncing ({percentage}%)")
        }
        None => label.to_owned(),
    }
}
#[component]
pub fn MountStatus(label: String, #[props(default)] issues: bool) -> Element {
    rsx! { span { class: "mount-status", span { "{label}" }
        span { class: "mount-issue-slot",
            if issues { span { class: "mount-issue-icon", role: "img", "aria-label": "Mount has issues; expand for details", title: "Expand for issue details", Icon { name: "alert", size: 15 } } }
        }
    }}
}
#[component]
pub fn Diagnostics(
    value: Option<MountDiagnostics>,
    #[props(default)] binding_error: Option<String>,
) -> Element {
    let current = value
        .as_ref()
        .and_then(|value| value.current.error.as_deref());
    let binding = binding_error
        .as_deref()
        .filter(|error| Some(*error) != current);
    let files = value.as_ref().map(active_file_issues).unwrap_or_default();
    rsx! {
        if let Some(activity) = value.as_ref().and_then(|value| value.current.activity.as_ref()) {
            dl { class: "mount-details-grid",
                dt { "Current phase" } dd { "{phase(activity.phase)}" }
                dt { "Entries scanned" } dd { "{activity.entries_scanned}" }
                dt { "Data staged" } dd { "{size(activity.bytes_staged)}" }
                if activity.metrics.staging_bytes_total > 0 {
                    dt { "Staging total" } dd { "{size(activity.metrics.staging_bytes_total)}" }
                }
                dt { "Data transferred" } dd { "{size(activity.bytes_transferred)}" }
                dt { "Elapsed" } dd { "{activity.elapsed_ms / 1000} s" }
            }
        }
        if is_issue_active(value.as_ref()) || binding.is_some() {
            section { class: "mount-issues", h4 { "Issues" }
                if let Some(message) = current { p { role: "alert", "{message}" } }
                if let Some(message) = binding { p { role: "alert", "{message}" } }
                for (issue, last_seen) in files {
                    div { class: "mount-file-issue",
                        strong { "{issue_label(issue.code)}" }
                        span { class: "mono small", "{issue.path}" }
                        p { "{issue.message}" }
                        span { class: "small muted", "Last seen {timestamp(&serde_json::json!(last_seen / 1000))}" }
                    }
                }
                if value.as_ref().is_some_and(|value| value.current.issues_truncated) {
                    p { class: "small muted", "Some issue details are omitted." }
                }
            }
        }
    }
}
fn phase(value: SyncPhase) -> &'static str {
    match value {
        SyncPhase::Preparing => "Preparing",
        SyncPhase::ScanningSource => "Scanning source",
        SyncPhase::ScanningGuest => "Scanning destination",
        SyncPhase::Planning => "Planning changes",
        SyncPhase::Staging => "Staging files",
        SyncPhase::Applying => "Applying changes",
        SyncPhase::Committing => "Completing synchronization",
        SyncPhase::Complete => "Complete",
    }
}

#[cfg(test)]
#[path = "tests/diagnostics_tests.rs"]
mod tests;
