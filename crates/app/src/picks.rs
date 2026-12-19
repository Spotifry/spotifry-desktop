//! Select mode: which songs of a page are ticked (by place in the list). Picks belong to the visit they started on.

use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picks {
    pub active: bool,
    pub ids: BTreeSet<usize>,
    pub last: Option<usize>,
    /// The nav key of the visit the picking started on.
    pub owner: u64,
}

impl Picks {
    pub fn start(&mut self) {
        self.active = true;
    }

    pub fn toggle(&mut self, i: usize) {
        self.active = true;
        if !self.ids.remove(&i) {
            self.ids.insert(i);
        }
        self.last = Some(i);
    }

    /// Ticks from the last toggled song to `to`; with none toggled yet, only `to`.
    pub fn range(&mut self, to: usize) {
        self.active = true;
        let from = self.last.unwrap_or(to);
        self.ids.extend(from.min(to)..=from.max(to));
        self.last = Some(to);
    }

    pub fn all(&mut self, n: usize) {
        self.ids = (0..n).collect();
    }

    pub fn none(&mut self) {
        self.ids.clear();
    }

    pub fn leave(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PicksMsg {
    Start,
    Toggle(usize),
    Range(usize),
    All(usize),
    None,
    Leave,
    /// The select bar sends `Effect::SaveMany` itself (only the page has the songs); nothing to change here.
    SaveAll {
        export: bool,
    },
}

pub(crate) fn update(picks: &mut Picks, owner: u64, m: PicksMsg) {
    match m {
        PicksMsg::Start => picks.start(),
        PicksMsg::Toggle(i) => picks.toggle(i),
        PicksMsg::Range(i) => picks.range(i),
        PicksMsg::All(n) => picks.all(n),
        PicksMsg::None => picks.none(),
        PicksMsg::Leave => picks.leave(),
        PicksMsg::SaveAll { .. } => {}
    }
    // a visit that goes leaves its picks, so what is active belongs to the visit now showing
    if picks.active {
        picks.owner = owner;
    }
}

/// The line under "N selected" in the select bar.
pub fn select_line_text(n: usize, saved: usize) -> String {
    match (n, saved) {
        (0, _) => "Tick songs to save them".into(),
        (_, 0) if n == 1 => "1 song to save".into(),
        (_, 0) => format!("{n} songs to save"),
        (_, 1) => "1 of these is already saved. It won’t be saved again.".into(),
        _ => format!("{saved} of these are already saved. They won’t be saved again."),
    }
}
