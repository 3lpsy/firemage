/// The live end of a log view: the bottom when oldest lines come first, the top otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    #[default]
    Bottom,
    Top,
}

/// Whether a view sticks to its live end, and how many lines arrived while it did not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Follow {
    following: bool,
    unseen: usize,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            following: true,
            unseen: 0,
        }
    }
}

impl Follow {
    pub fn is_following(self) -> bool {
        self.following
    }

    pub fn unseen(self) -> usize {
        self.unseen
    }

    /// A scroll settles the state: at the live end the view follows again, elsewhere it pauses.
    pub fn on_scroll(&mut self, at_edge: bool) {
        if at_edge {
            *self = Self::default();
        } else {
            self.following = false;
        }
    }

    /// Lines appended at the live end; a paused view counts them for the footer.
    pub fn on_arrivals(&mut self, count: usize) {
        if !self.following {
            self.unseen = self.unseen.saturating_add(count);
        }
    }

    pub fn jump(&mut self) {
        *self = Self::default();
    }

    /// The footer's status text.
    pub fn label(self) -> String {
        match (self.following, self.unseen) {
            (true, _) => "Following".into(),
            (false, 0) => "Paused".into(),
            (false, count) => format!("Paused, {count} new"),
        }
    }
}

fn element(id: &str) -> Option<web_sys::Element> {
    web_sys::window()?.document()?.get_element_by_id(id)
}

/// Within a line of the edge counts as there, so a refresh that grows the log keeps up.
pub fn is_at_edge(id: &str, edge: Edge) -> bool {
    element(id).is_none_or(|el| match edge {
        Edge::Bottom => el.scroll_top() + el.client_height() + 24 >= el.scroll_height(),
        Edge::Top => el.scroll_top() <= 24,
    })
}

pub fn scroll_to_edge(id: &str, edge: Edge) {
    if let Some(el) = element(id) {
        el.set_scroll_top(match edge {
            Edge::Bottom => el.scroll_height(),
            Edge::Top => 0,
        });
    }
}
