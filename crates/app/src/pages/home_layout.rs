//! Which sections Home shows, and in what order (Edit Home). Kept in the prefs as one line: the movable sections in
//! order, a `-` before each hidden one, `-cards` when the cards under the song are hidden.

use super::home_discover::{country_name, time_word};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    /// Your rotation and Radio: always first, can only be hidden.
    Cards,
    Keep,
    Recent,
    /// Latest releases of the picked artists.
    Mine,
    Trend,
    ForYou,
    Videos,
    Playlists,
    Artists,
    New,
    Daily,
    ForThis,
    TopArtists,
    Mixes,
    Charts,
    World,
    Throwback,
    Themed,
    Moods,
    Most,
}

impl Section {
    /// The movable ones, in their default order.
    pub const MOVABLE: [Section; 19] = [
        Section::Keep,
        Section::Recent,
        Section::Mine,
        Section::Trend,
        Section::ForYou,
        Section::Videos,
        Section::Playlists,
        Section::Artists,
        Section::New,
        Section::Daily,
        Section::ForThis,
        Section::TopArtists,
        Section::Mixes,
        Section::Charts,
        Section::World,
        Section::Throwback,
        Section::Themed,
        Section::Moods,
        Section::Most,
    ];

    fn key(self) -> &'static str {
        match self {
            Section::Cards => "cards",
            Section::Keep => "keep",
            Section::Recent => "recent",
            Section::Mine => "mine",
            Section::Trend => "trend",
            Section::ForYou => "foryou",
            Section::Videos => "videos",
            Section::Playlists => "lists",
            Section::Artists => "artists",
            Section::New => "new",
            Section::Daily => "daily",
            Section::ForThis => "forthis",
            Section::TopArtists => "top",
            Section::Mixes => "mixes",
            Section::Charts => "charts",
            Section::World => "world",
            Section::Throwback => "throw",
            Section::Themed => "themed",
            Section::Moods => "moods",
            Section::Most => "most",
        }
    }

    fn of(key: &str) -> Option<Section> {
        Self::MOVABLE
            .into_iter()
            .chain([Section::Cards])
            .find(|s| s.key() == key)
    }

    pub fn name(self) -> String {
        match self {
            Section::Trend => format!("Trending in {}", country_name()),
            Section::Daily => format!("Today's top songs in {}", country_name()),
            Section::TopArtists => format!("Top artists in {}", country_name()),
            Section::ForThis => format!("For this {}", time_word()),
            _ => self.plain().to_string(),
        }
    }

    fn plain(self) -> &'static str {
        match self {
            Section::Cards => "Your rotation and Radio",
            Section::Keep => "Keep listening",
            Section::Recent => "Recently played",
            Section::Mine => "New from your artists",
            Section::ForYou => "For you",
            Section::Videos => "New music videos",
            Section::Playlists => "Your playlists",
            Section::Artists => "Your artists",
            Section::New => "New albums and singles",
            Section::Mixes => "Song mixes",
            Section::Charts => "Charts",
            Section::World => "Around the world",
            Section::Throwback => "Throwback",
            Section::Themed => "Today's themed picks",
            Section::Moods => "Moods and genres",
            Section::Most => "Most played",
            Section::Trend | Section::Daily | Section::TopArtists | Section::ForThis => "",
        }
    }

    /// The line under the name in Edit Home.
    pub fn line(self) -> &'static str {
        match self {
            Section::Cards => "Stays under the song you're playing",
            Section::Keep => "Mixes for this time of day, and one from your last song",
            Section::Recent => "Your last songs",
            Section::Mine => "Latest releases from artists you picked",
            Section::Trend => "The country's top 20 songs today",
            Section::ForYou => "Songs picked from what you play",
            Section::Videos => "Fresh videos, 16:9",
            Section::Playlists => "Your newest playlists, and a new one",
            Section::Artists => "The artists you picked for Home",
            Section::New => "Fresh releases this month",
            Section::Daily => "The daily chart, with ranks",
            Section::ForThis => "One mood, picked by the time of day",
            Section::TopArtists => "Who the country is playing this week",
            Section::Mixes => "A dense grid of songs to start with",
            Section::Charts => "Top 100 for your country, the world and more",
            Section::World => "Top songs on the global chart",
            Section::Throwback => "Playlists by decade, 70s to 10s",
            Section::Themed => "The shelf YouTube Music features today",
            Section::Moods => "One row of ways to browse",
            Section::Most => "Your top songs of all time",
        }
    }

    fn hidden_by_default(self) -> bool {
        self == Section::Most
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Every movable section once.
    pub order: Vec<Section>,
    /// Sorted, so equal layouts compare equal.
    pub hidden: Vec<Section>,
}

impl Default for Layout {
    fn default() -> Self {
        let all = [Section::Cards].into_iter().chain(Section::MOVABLE);
        Layout {
            order: Section::MOVABLE.to_vec(),
            hidden: all.filter(|s| s.hidden_by_default()).collect(),
        }
    }
}

impl Layout {
    /// Unknown words are skipped; sections the line doesn't name (added later) take their default place.
    pub fn parse(line: Option<&str>) -> Layout {
        let Some(line) = line else {
            return Layout::default();
        };
        let mut out = Layout {
            order: vec![],
            hidden: vec![],
        };
        let mut named = vec![];
        for word in line.split(',').map(str::trim) {
            let (off, key) = match word.strip_prefix('-') {
                Some(k) => (true, k),
                None => (false, word),
            };
            let Some(s) = Section::of(key).filter(|s| !named.contains(s)) else {
                continue;
            };
            named.push(s);
            if off {
                out.hidden.push(s);
            }
            if s != Section::Cards {
                out.order.push(s);
            }
        }
        // a section the line doesn't name goes after the one before it in the default order
        for (i, s) in Section::MOVABLE
            .into_iter()
            .enumerate()
            .filter(|(_, s)| !named.contains(s))
        {
            let after = Section::MOVABLE[..i]
                .iter()
                .rev()
                .find_map(|p| out.order.iter().position(|o| o == p));
            out.order.insert(after.map_or(0, |at| at + 1), s);
            if s.hidden_by_default() {
                out.hidden.push(s);
            }
        }
        out.hidden.sort();
        out
    }

    pub fn to_line(&self) -> String {
        let word = |s: Section| format!("{}{}", if self.shown(s) { "" } else { "-" }, s.key());
        [Section::Cards]
            .into_iter()
            .chain(self.order.iter().copied())
            .map(word)
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn shown(&self, s: Section) -> bool {
        !self.hidden.contains(&s)
    }

    /// The movable section at `from` moved to `to`, both places in `order`.
    pub fn moved(&self, from: usize, to: usize) -> Layout {
        let mut out = self.clone();
        if from < out.order.len() && to < out.order.len() {
            let s = out.order.remove(from);
            out.order.insert(to, s);
        }
        out
    }

    pub fn toggled(&self, s: Section) -> Layout {
        let mut out = self.clone();
        match out.hidden.iter().position(|h| *h == s) {
            Some(i) => {
                out.hidden.remove(i);
            }
            None => {
                out.hidden.push(s);
                out.hidden.sort();
            }
        }
        out
    }

    /// The sections Home draws, in order.
    pub fn visible(&self) -> Vec<Section> {
        [Section::Cards]
            .into_iter()
            .chain(self.order.iter().copied())
            .filter(|s| self.shown(*s))
            .collect()
    }

    pub fn read(settings: &store::Settings) -> Layout {
        Layout::parse(settings.home_layout().as_deref())
    }

    /// The default writes nothing, so a later default order reaches it.
    pub fn write(&self, settings: &store::Settings) {
        let line = (*self != Layout::default()).then(|| self.to_line());
        settings.set_home_layout(line.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Section::*;

    fn settings() -> store::Settings {
        store::Settings::new(store::PrefsFile::in_memory())
    }

    #[test]
    fn default_order() {
        let d = Layout::default();
        assert_eq!(d.visible().len(), 19);
        assert_eq!(d.visible()[..5], [Cards, Keep, Recent, Mine, Trend]);
        assert!(!d.shown(Most));
        assert_eq!(Layout::read(&settings()), d);
        assert_eq!(Layout::parse(Some(&d.to_line())), d);
    }

    #[test]
    fn reorder_and_hide_are_kept() {
        let s = settings();
        let l = Layout::read(&s)
            .moved(18, 0)
            .toggled(Recent)
            .toggled(Cards)
            .toggled(Most);
        l.write(&s);
        let back = Layout::read(&s);
        assert_eq!(back, l);
        assert_eq!(back.visible()[..3], [Most, Keep, Mine]);
        assert!(s.home_layout().unwrap().starts_with("-cards,most,keep,-recent,mine,"));
    }

    #[test]
    fn reset_clears_the_saved_line() {
        let s = settings();
        Layout::read(&s).moved(0, 3).write(&s);
        assert!(s.home_layout().is_some());
        Layout::default().write(&s);
        assert_eq!(s.home_layout(), None);
        assert_eq!(Layout::read(&s), Layout::default());
    }

    #[test]
    fn odd_lines_still_give_every_section() {
        let l = Layout::parse(Some("artists,bogus,artists,-keep"));
        assert_eq!(l.order.len(), 19);
        assert_eq!(l.order[..2], [Artists, New]);
        assert_eq!(l.hidden, [Keep, Most]);
        assert_eq!(Layout::default().moved(0, 99), Layout::default());
    }

    #[test]
    fn sections_added_later_land_in_their_default_place() {
        // a line saved before the discovery shelves, with Recent moved to the end
        let l = Layout::parse(Some("cards,keep,foryou,lists,artists,most,recent"));
        let at = |s| l.order.iter().position(|o| *o == s).unwrap();
        // each follows the section before it in the default order, wherever that one was moved
        assert_eq!([at(Mine), at(Trend)], [at(Recent) + 1, at(Recent) + 2]);
        assert_eq!(at(Videos), at(ForYou) + 1);
        assert_eq!([at(New), at(Daily)], [at(Artists) + 1, at(Artists) + 2]);
        assert!(at(Moods) < at(Most));
        assert!(l.hidden.is_empty());
    }
}
