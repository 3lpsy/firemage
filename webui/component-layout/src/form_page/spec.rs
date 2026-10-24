/// One collapsible section: its full DOM id (`vm-section-machine`), index title and whether it
/// starts open. Pages keep these as consts so the index and the section share one definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub open: bool,
}

impl SectionSpec {
    pub const fn open(id: &'static str, title: &'static str) -> Self {
        Self {
            id,
            title,
            open: true,
        }
    }
    pub const fn closed(id: &'static str, title: &'static str) -> Self {
        Self {
            id,
            title,
            open: false,
        }
    }
}

/// Breadcrumb step; an empty `href` renders plain text.
#[derive(Clone, Debug, PartialEq)]
pub struct Crumb {
    pub label: String,
    pub href: String,
}

impl Crumb {
    pub fn link(label: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            href: href.into(),
        }
    }
    pub fn text(label: impl Into<String>) -> Self {
        Self::link(label, "")
    }
}

/// Page breadcrumb trail, the current step ("Create", "Edit") and the `h1`.
#[derive(Clone, Debug, PartialEq)]
pub struct FormHeading {
    pub crumbs: Vec<Crumb>,
    pub current: String,
    pub title: String,
}

/// Actions bar: `hint` on the left, Cancel and the `submit` button on the right. `busy` disables
/// both buttons; `blocked` disables only submit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormActions {
    pub hint: String,
    pub submit: String,
    pub busy: bool,
    pub blocked: bool,
}
