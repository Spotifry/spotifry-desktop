use crate::LibraryData;
use engine::Move;
use model::PlaylistId;

/// The lit rail item (`app::Page` is the host trait for pages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    Search,
    Library,
    Radio,
    NowPlaying,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryView {
    Songs,
    Playlists,
    Artists,
    Folder,
}

/// `Found(link)` is every album, single, found playlist and artist page.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Home,
    Search,
    Library(LibraryView),
    Playlist(PlaylistId),
    NowPlaying,
    Settings,
    Equalizer,
    Skins,
    MusicBot,
    Rotation,
    Radio,
    Saving,
    Artists,
    Found(sources::PageLink),
    MoodList(&'static str),
    Picture(crate::pages::ShareTarget),
}

#[derive(Clone, Debug, PartialEq)]
pub enum NavMsg {
    Go(Route),
    Tab(Route),
    Replace(Route),
    Back,
    Forward,
}

impl Route {
    /// The rail item this route belongs to.
    pub fn page(&self) -> Tab {
        match self {
            Route::Home | Route::Rotation | Route::Artists | Route::Picture(_) => Tab::Home,
            Route::Radio => Tab::Radio,
            Route::Search | Route::Found(_) | Route::MoodList(_) => Tab::Search,
            Route::Library(_) | Route::Playlist(_) | Route::Saving => Tab::Library,
            Route::NowPlaying => Tab::NowPlaying,
            Route::Settings | Route::Equalizer | Route::Skins | Route::MusicBot => Tab::Settings,
        }
    }
}

fn root_of(tab: Tab) -> Route {
    match tab {
        Tab::Home => Route::Home,
        Tab::Search => Route::Search,
        Tab::Library => Route::Library(LibraryView::Songs),
        Tab::Radio => Route::Radio,
        Tab::NowPlaying => Route::NowPlaying,
        Tab::Settings => Route::Settings,
    }
}

fn is_root(r: &Route) -> bool {
    *r == root_of(r.page()) || matches!(r, Route::Library(_))
}

/// The title Back shows for the page it returns to.
pub fn back_title(r: &Route, data: &LibraryData) -> String {
    match r {
        Route::Home => "Home".into(),
        Route::Search => "Search".into(),
        Route::Library(_) => "Library".into(),
        Route::NowPlaying => "Now playing".into(),
        Route::Settings => "Settings".into(),
        Route::Equalizer => "Equalizer".into(),
        Route::Skins => "Skins".into(),
        Route::MusicBot => "Music bot".into(),
        Route::Rotation => "Your rotation".into(),
        Route::Radio => "Radio".into(),
        Route::Saving => "Saving".into(),
        Route::Artists => "Your artists".into(),
        Route::Picture(_) => "Picture".into(),
        Route::MoodList(name) => (*name).into(),
        Route::Found(link) => link.name.clone(),
        Route::Playlist(id) => data
            .playlists
            .iter()
            .find(|p| p.playlist.id == *id)
            .map_or_else(|| "Playlist".into(), |p| p.playlist.name.clone()),
    }
}

/// Where Back goes: the visits since the last tab, newest last. Each visit has its own key for per-visit state.
#[derive(Debug)]
pub struct NavStack {
    stack: Vec<(Route, u64)>,
    serial: u64,
    /// Visits left by Back, the next one last.
    forward: Vec<(Route, u64)>,
    last_move: Move,
    dropped: Vec<u64>,
}

impl NavStack {
    /// The page a tab opens on.
    pub fn root_of(tab: Tab) -> Route {
        root_of(tab)
    }

    pub fn new(start: Route) -> Self {
        Self {
            stack: vec![(start, 0)],
            serial: 1,
            forward: Vec::new(),
            last_move: Move::Tab,
            dropped: Vec::new(),
        }
    }

    pub fn current(&self) -> &Route {
        &self.stack[self.stack.len() - 1].0
    }

    /// Changes with every visit, so per-visit state can tell visits apart.
    pub fn key(&self) -> u64 {
        self.stack[self.stack.len() - 1].1
    }

    pub fn last_move(&self) -> Move {
        self.last_move
    }

    /// The page before, or this page's tab root when it was opened on its own.
    pub fn previous(&self) -> Option<Route> {
        let n = self.stack.len();
        if n > 1 {
            return Some(self.stack[n - 2].0.clone());
        }
        let root = root_of(self.current().page());
        (root != *self.current()).then_some(root)
    }

    /// The lit tab: a tab's own page lights itself, a page under one lights the tab the walk started from.
    pub fn page(&self) -> Tab {
        if is_root(self.current()) {
            self.current().page()
        } else {
            self.stack[0].0.page()
        }
    }

    /// Keys of visits gone for good since the last call.
    pub fn take_dropped(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.dropped)
    }

    fn visit(&mut self, r: Route) -> (Route, u64) {
        self.serial += 1;
        (r, self.serial - 1)
    }

    pub fn go(&mut self, to: Route) {
        if to == *self.current() {
            return;
        }
        self.drop_forward();
        let v = self.visit(to);
        self.stack.push(v);
        self.last_move = Move::Deeper;
    }

    fn drop_forward(&mut self) {
        self.dropped.extend(self.forward.drain(..).map(|v| v.1));
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// False when Back hasn't left anything to return to.
    pub fn forward(&mut self) -> bool {
        let Some(v) = self.forward.pop() else { return false };
        self.stack.push(v);
        self.last_move = Move::Deeper;
        true
    }

    pub fn tab(&mut self, root: Route) {
        if self.stack.len() == 1 && *self.current() == root {
            return;
        }
        self.drop_forward();
        self.dropped.extend(self.stack.iter().map(|v| v.1));
        let v = self.visit(root);
        self.stack = vec![v];
        self.last_move = Move::Tab;
    }

    /// Another view of the same page (Library's lists): no extra step for Back.
    pub fn replace(&mut self, to: Route) {
        if to == *self.current() {
            return;
        }
        self.drop_forward();
        let v = self.visit(to);
        let old = self.stack.pop().map_or(0, |o| o.1);
        self.dropped.push(old);
        self.stack.push(v);
        self.last_move = Move::Tab;
    }

    /// False at a tab's root, where there is nowhere to go back to.
    pub fn back(&mut self) -> bool {
        if self.stack.len() > 1 {
            self.forward.extend(self.stack.pop());
        } else {
            let Some(root) = self.previous() else { return false };
            let v = self.visit(root);
            self.forward.push(std::mem::replace(&mut self.stack[0], v));
        }
        self.last_move = Move::Back;
        true
    }
}

pub(crate) fn update(nav: &mut NavStack, m: NavMsg) {
    match m {
        NavMsg::Go(r) => nav.go(r),
        NavMsg::Tab(r) => nav.tab(r),
        NavMsg::Replace(r) => nav.replace(r),
        NavMsg::Back => {
            nav.back();
        }
        NavMsg::Forward => {
            nav.forward();
        }
    }
}
