use firemage_wire_vm_log::{VmId, VmLogSource};
use std::fmt;
use tracing::field::{Field, Visit};

/// The VM id field that ties an event or span to a VM's log; a comma list such as a shared
/// mount's attached VMs copies the event into each one's log.
pub const VM_FIELD: &str = "vm";
/// Names the event's `VmLogSource`, for an event or every event in a span.
pub const SOURCE_FIELD: &str = "log_source";
/// `vm_log = false` keeps one event out of the VM log, such as a polling read's request line.
pub const OPT_OUT_FIELD: &str = "vm_log";

const MAX_MESSAGE: usize = 4096;
const MAX_VALUE: usize = 1024;
pub(crate) const MAX_FIELDS: usize = 32;

/// What one event or span says about routing, plus its other fields as text.
#[derive(Default)]
pub(crate) struct Fields {
    pub(crate) vms: Vec<VmId>,
    pub(crate) source: Option<VmLogSource>,
    pub(crate) is_opted_out: bool,
    pub(crate) message: Option<String>,
    pub(crate) values: Vec<(&'static str, String)>,
}

impl Fields {
    fn set(&mut self, field: &Field, text: String) {
        match field.name() {
            VM_FIELD => {
                self.vms = text
                    .split(',')
                    .filter_map(|id| VmId::parse(id.trim()))
                    .collect();
                self.vms.sort();
                self.vms.dedup();
            }
            SOURCE_FIELD => self.source = VmLogSource::parse(&text),
            "message" => self.message = Some(truncate(text, MAX_MESSAGE)),
            name if name.starts_with("log.") => {}
            name => {
                let text = truncate(text, MAX_VALUE);
                let count = self.values.len();
                match self.values.iter_mut().find(|(key, _)| *key == name) {
                    Some(entry) => entry.1 = text,
                    None if count < MAX_FIELDS => self.values.push((name, text)),
                    None => {}
                }
            }
        }
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.set(field, value.to_owned());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        if field.name() == OPT_OUT_FIELD {
            self.is_opted_out = !value;
        } else {
            self.set(field, value.to_string());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.set(field, format!("{value:?}"));
    }
}

fn truncate(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}
