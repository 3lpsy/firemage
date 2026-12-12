//! Form controls, dialogs, notices, and compact resource summaries.
mod alias_hint;
mod clipboard;
mod focus;
mod icon;
mod menu;
mod outbound;
mod pagination;
mod resource_select;
mod secret_field_label;
mod section;
mod terminal_keys;
mod time_bound;
mod vm_preferences;
mod vm_shutdown;
mod vm_updates;
pub use alias_hint::{ALIAS_HINT, AliasHint};
pub use clipboard::{CopyButton, CopySource, terminal_copy_binder};
pub use icon::Icon;
pub use menu::{Menu, MenuItem};
pub use outbound::{OutboundConnectionField, OutboundProxyChoice};
pub use pagination::{PageState, Pager, Pagination, use_pagination};
pub use resource_select::ResourceSelect;
pub use secret_field_label::SecretFieldLabel;
pub use section::{IconButton, RowDisclosure, SectionHeading};
pub use terminal_keys::{TerminalKeys, terminal_interaction_binder};
pub use time_bound::{TimeBound, datetime_local, datetime_ms};
pub use vm_preferences::VmPreferences;
pub use vm_shutdown::{is_vm_shutting_down, vm_status};
pub use vm_updates::{VmUpdateHint, is_vm_stable, is_vm_stopped, is_vm_update_allowed};

pub use pagination::{CursorPager, CursorPagination, use_cursor_pagination};

mod resource_outbound;
pub use resource_outbound::{ConnectionDetails, ResourceConnectionField, ResourceSourceDetails};

mod controls;
pub use controls::*;
