//! Shared page layouts. `catalog` frames tabbed list pages with search, linked rows and an
//! inspector; `form_page` frames create/edit pages with a section index and an actions bar.
mod catalog;
mod form_page;
pub use catalog::*;
pub use form_page::*;

mod draft_guard;
pub use draft_guard::{DraftGuard, DraftLeaveConfirm, use_draft_guard};
