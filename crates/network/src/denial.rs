use crate::MonitorRules;

pub(crate) fn inet(monitor: Option<MonitorRules>, from_guest: bool) -> String {
    let log = match monitor {
        Some(MonitorRules {
            group: Some(group),
            rate,
        }) => format!(
            "limit rate {rate}/second log prefix \"fm:inet:{}\" group {group} snaplen 128;",
            if from_guest { "out" } else { "in" }
        ),
        _ => String::new(),
    };
    let verdict = if monitor.is_some() {
        "counter drop comment \"denied\";"
    } else {
        "drop;"
    };
    log + verdict
}
