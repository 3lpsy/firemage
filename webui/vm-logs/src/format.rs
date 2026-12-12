use firemage_wire_vm_log::{VmLogLevel, VmLogRecord};

/// Fields shown after a collapsed line's message; expanding shows them all.
pub const INLINE_FIELDS: usize = 3;

pub fn level_label(level: VmLogLevel) -> &'static str {
    match level {
        VmLogLevel::Error => "ERR",
        VmLogLevel::Warn => "WARN",
        VmLogLevel::Info => "INFO",
        VmLogLevel::Debug => "DEBUG",
    }
}

/// `HH:MM:SS.mmm` in the browser's zone; native builds (tests) use UTC.
pub fn clock(at: i64) -> String {
    let offset = zone_offset_ms(at);
    let ms = (at - offset).rem_euclid(86_400_000);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// `clock` without milliseconds, for the summary line.
pub fn clock_seconds(at: i64) -> String {
    let mut text = clock(at);
    text.truncate(8);
    text
}

/// Milliseconds the local zone is behind UTC at `at`, as `Date.getTimezoneOffset` reports.
fn zone_offset_ms(at: i64) -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(at as f64));
        (date.get_timezone_offset() * 60_000.0) as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = at;
        0
    }
}

/// The first fields of a collapsed line, verbatim: the server has already scrubbed them.
pub fn inline_fields(record: &VmLogRecord) -> Vec<(&str, &str)> {
    record
        .fields
        .iter()
        .take(INLINE_FIELDS)
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect()
}

/// `text` split into runs, `true` where it matches `needle` ignoring ASCII case.
pub fn highlight<'a>(text: &'a str, needle: &str) -> Vec<(&'a str, bool)> {
    let needle = needle.trim();
    if needle.is_empty() {
        return vec![(text, false)];
    }
    let mut runs = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index + needle.len() <= text.len() {
        let matched = text.is_char_boundary(index)
            && text.is_char_boundary(index + needle.len())
            && text[index..index + needle.len()].eq_ignore_ascii_case(needle);
        if matched {
            if start < index {
                runs.push((&text[start..index], false));
            }
            runs.push((&text[index..index + needle.len()], true));
            index += needle.len();
            start = index;
        } else {
            index += 1;
        }
    }
    if start < text.len() {
        runs.push((&text[start..], false));
    }
    runs
}

/// One line as Copy writes it: time, level, source, message and every field.
pub fn plain_line(record: &VmLogRecord) -> String {
    let mut line = format!(
        "{} {} {} {}",
        clock(record.at),
        level_label(record.level),
        record.source.as_str(),
        record.message
    );
    for (key, value) in &record.fields {
        line.push_str(&format!(" {key}={value}"));
    }
    line
}
