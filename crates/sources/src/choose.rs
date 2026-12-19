//! The race between sources: which copy of a song plays, and the better one offered for the next play.

use crate::lossless::{AddOns, JioSaavn, Lossless, MONOCHROME};
use crate::youtube::YouTube;
use crate::{Result, Song, SourceError, SourceSettings, Stream};
use futures_util::future::{BoxFuture, Shared};
use futures_util::stream::{FuturesUnordered, StreamExt};
use futures_util::{FutureExt, future};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_millis(5_000);
const BACKGROUND_WAIT: Duration = Duration::from_millis(25_000);
const ADDON_WAIT: Duration = Duration::from_millis(60_000);

/// How good a source's sound is: lossless (Monochrome or an add-on), then JioSaavn's 320 kbps, then YouTube.
/// 0 for a song not kept anywhere.
pub fn quality_rank(origin: Option<&str>) -> u8 {
    match origin {
        Some(MONOCHROME) => 3,
        o if is_add_on_origin(o) => 3,
        Some("saavn") => 2,
        Some("youtube") => 1,
        _ => 0,
    }
}

/// A copy from one of the listener's add-ons: `addon-<key>`.
pub fn is_add_on_origin(origin: Option<&str>) -> bool {
    origin.is_some_and(|o| o.starts_with("addon-"))
}

/// Where a song comes from, in the listener's words. `local` and `saved` are the app's own wording;
/// `add_on_label` gives an add-on's name by its key, or None when it was never known.
pub fn origin_name(
    origin: Option<&str>,
    local: &str,
    saved: &str,
    add_on_label: &dyn Fn(&str) -> Option<String>,
) -> String {
    if let Some(key) = origin.and_then(|o| o.strip_prefix("addon-")) {
        return add_on_label(key).unwrap_or_else(|| "Removed add-on".into());
    }
    match origin {
        Some(MONOCHROME) => "Monochrome",
        Some("saavn") => "JioSaavn",
        Some("youtube") => "YouTube",
        Some("local") => local,
        Some("saved") => saved,
        _ => "Not known yet",
    }
    .into()
}

/// "Hi-Fi Box · add-on", or "· removed add-on" once it is gone; None for a key never seen.
pub fn add_on_label(key: &str, names: &HashMap<String, String>, installed: &HashSet<String>) -> Option<String> {
    let name = names.get(key)?;
    let kind = if installed.contains(key) {
        "add-on"
    } else {
        "removed add-on"
    };
    Some(format!("{name} · {kind}"))
}

type Answer = Shared<BoxFuture<'static, Option<Stream>>>;

/// Waits until the channel holds a settled answer.
fn settled(mut rx: watch::Receiver<Option<Option<Stream>>>) -> Answer {
    async move {
        rx.wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|v| v.clone())
            .flatten()
    }
    .boxed()
    .shared()
}

#[derive(Default)]
struct RaceState {
    /// None while still asking (or dropped below a better copy).
    answers: Vec<Option<Option<Stream>>>,
    aborts: Vec<Option<AbortHandle>>,
}

struct RaceInner {
    state: Mutex<RaceState>,
    winner: watch::Sender<Option<Option<Stream>>>,
    first: watch::Sender<Option<Option<Stream>>>,
}

impl RaceInner {
    fn settle(&self) {
        let to_abort: Vec<AbortHandle> = {
            let st = self.state.lock().unwrap();
            let found = |a: &Option<Option<Stream>>| a.as_ref().is_some_and(Option::is_some);
            match st.answers.iter().position(found) {
                Some(top) => {
                    let copy = st.answers[top].clone().flatten();
                    // settled on every answer, so the first time one exists it is the first to arrive
                    once(&self.first, copy.clone());
                    if st.answers[..top].iter().all(Option::is_some) {
                        once(&self.winner, copy);
                    }
                    st.aborts[top + 1..].iter().flatten().cloned().collect()
                }
                None => {
                    if st.answers.iter().all(Option::is_some) {
                        once(&self.first, None);
                        once(&self.winner, None);
                    }
                    vec![]
                }
            }
        };
        to_abort.iter().for_each(AbortHandle::abort);
    }
}

/// Settles `tx` the first time only.
fn once(tx: &watch::Sender<Option<Option<Stream>>>, answer: Option<Stream>) {
    tx.send_if_modified(|v| v.is_none() && v.replace(answer).is_none());
}

/// Marks an ask finished with nothing when it is dropped or panics before answering.
struct Slot {
    race: Arc<RaceInner>,
    i: usize,
    answered: bool,
}

impl Slot {
    fn put(&mut self, answer: Option<Stream>) {
        self.answered = true;
        self.race.state.lock().unwrap().answers[self.i] = Some(answer);
        self.race.settle();
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if !self.answered {
            // a dropped ask is below a found copy, so marking it done never changes the winner
            if let Ok(mut st) = self.race.state.lock() {
                st.answers[self.i] = Some(None);
            }
            self.race.settle();
        }
    }
}

/// All asks run at once; the order of the list decides. A copy found cancels everything below it, and is the
/// `winner` once nothing above it is still asking. Each ask brings its own time limit.
#[derive(Clone)]
pub struct OrderedRace {
    inner: Arc<RaceInner>,
    winner: Answer,
    first: Answer,
}

impl OrderedRace {
    /// Spawns every ask on the current tokio runtime.
    pub fn new(asks: Vec<BoxFuture<'static, Option<Stream>>>) -> OrderedRace {
        let (winner, winner_rx) = watch::channel(None);
        let (first, first_rx) = watch::channel(None);
        let inner = Arc::new(RaceInner {
            state: Mutex::new(RaceState {
                answers: vec![None; asks.len()],
                aborts: vec![None; asks.len()],
            }),
            winner,
            first,
        });
        for (i, ask) in asks.into_iter().enumerate() {
            let mut slot = Slot {
                race: inner.clone(),
                i,
                answered: false,
            };
            // the lock is held while spawning so an ask that answers at once finds its neighbours' abort handles
            let mut st = inner.state.lock().unwrap();
            let h = tokio::spawn(async move {
                let a = ask.await;
                slot.put(a);
            });
            st.aborts[i] = Some(h.abort_handle());
        }
        inner.settle();
        OrderedRace {
            inner,
            winner: settled(winner_rx),
            first: settled(first_rx),
        }
    }

    /// The highest copy in the list, or None when none had one.
    pub fn winner(&self) -> Answer {
        self.winner.clone()
    }

    /// Whichever copy came first, wherever it is in the list; None when none had one.
    pub fn first(&self) -> Answer {
        self.first.clone()
    }

    /// The highest copy found so far, for a caller who can't wait for the winner.
    pub fn best_so_far(&self) -> Option<Stream> {
        let st = self.inner.state.lock().unwrap();
        st.answers.iter().find_map(|a| a.clone().flatten())
    }
}

pub type YouTubeAsk = Arc<dyn Fn(Song, bool) -> BoxFuture<'static, Result<Stream>> + Send + Sync>;
pub type SaavnAsk = Arc<dyn Fn(Song) -> BoxFuture<'static, Option<Stream>> + Send + Sync>;
/// The lossless sources that may be asked now, in the listener's order.
pub type LosslessList = Arc<dyn Fn() -> Vec<Lossless> + Send + Sync>;

/// The lookups running for a song.
#[derive(Clone)]
struct Race {
    ll: Option<OrderedRace>,
    jio: Option<Answer>,
    yt: Shared<BoxFuture<'static, Result<Stream>>>,
}

struct Inner {
    youtube: YouTubeAsk,
    saavn: SaavnAsk,
    settings: watch::Receiver<SourceSettings>,
    lossless: LosslessList,
    better: mpsc::UnboundedSender<(Song, Stream)>,
    /// Shared per song id: a song tapped while one is running takes whatever answers first, not the whole wait.
    races: Mutex<HashMap<String, Race>>,
}

/// Every place a song can come from is asked at once, the lossless and JioSaavn ones given 25 s to answer (an
/// add-on 60 s). The lossless ones race as an `OrderedRace`: the highest in the list with a copy wins.
/// A song being played now starts from whichever answers first; a better copy arriving later is sent on `better`
/// so the stored copy can be upgraded between plays. A song looked up ahead of time (`patient`) waits for the best.
#[derive(Clone)]
pub struct ChoosingSource {
    inner: Arc<Inner>,
}

impl ChoosingSource {
    pub fn new(
        youtube: YouTubeAsk,
        saavn: SaavnAsk,
        settings: watch::Receiver<SourceSettings>,
        add_ons: LosslessList,
        better: mpsc::UnboundedSender<(Song, Stream)>,
    ) -> Self {
        ChoosingSource {
            inner: Arc::new(Inner {
                youtube,
                saavn,
                settings,
                lossless: add_ons,
                better,
                races: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Built over the real sources.
    pub fn from_sources(
        youtube: Arc<YouTube>,
        saavn: Arc<JioSaavn>,
        settings: watch::Receiver<SourceSettings>,
        add_ons: Arc<AddOns>,
        better: mpsc::UnboundedSender<(Song, Stream)>,
    ) -> Self {
        let yt: YouTubeAsk = Arc::new(move |song: Song, low: bool| {
            let y = youtube.clone();
            async move { y.resolve(&song, low).await }.boxed()
        });
        let jio: SaavnAsk = Arc::new(move |song: Song| {
            let j = saavn.clone();
            async move { j.find(&song, now_ms()).await }.boxed()
        });
        let ll: LosslessList = Arc::new(move || add_ons.in_order(now_ms()));
        Self::new(yt, jio, settings, ll, better)
    }

    fn jio_on(&self) -> bool {
        self.inner.settings.borrow().jiosaavn
    }

    pub fn waits_for_best(&self) -> bool {
        !(self.inner.lossless)().is_empty() || self.jio_on()
    }

    /// The best `quality_rank` the switches allow right now.
    pub fn best_rank(&self) -> u8 {
        if !(self.inner.lossless)().is_empty() {
            3
        } else if self.jio_on() {
            2
        } else {
            1
        }
    }

    /// `prefer`: the origin of bytes already kept for the song, carried on from so one song never mixes two sources.
    pub async fn resolve(&self, song: &Song, low: bool, patient: bool, prefer: Option<&str>) -> Result<Stream> {
        let me = &self.inner;
        if low || song.id.is_local() || prefer == Some("youtube") {
            return (me.youtube)(song.clone(), low).await;
        }
        let ll = (me.lossless)();
        let jio_on = self.jio_on();
        if ll.is_empty() && !jio_on {
            return (me.youtube)(song.clone(), low).await;
        }
        if let Some(prefer) = prefer {
            return self.carry_on(song, prefer, ll, jio_on).await;
        }
        let r = {
            let mut races = me.races.lock().unwrap();
            match races.get(&song.id.0) {
                Some(r) => r.clone(),
                None => {
                    let r = self.start(song, low, ll, jio_on);
                    races.insert(song.id.0.clone(), r.clone());
                    r
                }
            }
        };
        let chosen = if patient {
            let mut chosen = None;
            if let Some(ll) = &r.ll {
                chosen = timeout(WAIT, ll.winner())
                    .await
                    .ok()
                    .flatten()
                    .or_else(|| ll.best_so_far());
            }
            if chosen.is_none()
                && let Some(jio) = &r.jio
            {
                chosen = timeout(WAIT, jio.clone()).await.ok().flatten();
            }
            match chosen {
                Some(c) => c,
                None => r.yt.clone().await?,
            }
        } else {
            first_answer(&r).await?
        };
        // a lookup ahead settles after 5 s and that link is what plays: a better answer later must still be heard of
        self.offer_later(song, &r, &chosen);
        Ok(chosen)
    }

    fn start(&self, song: &Song, low: bool, ll: Vec<Lossless>, jio_on: bool) -> Race {
        let ll = (!ll.is_empty()).then(|| {
            OrderedRace::new(
                ll.iter()
                    .map(|l| ask((l.find)(song.clone()), wait_of(&l.origin)))
                    .collect(),
            )
        });
        let jio = jio_on.then(|| spawned(ask((self.inner.saavn)(song.clone()), BACKGROUND_WAIT)));
        let yt = tokio::spawn((self.inner.youtube)(song.clone(), low));
        let yt = async move { yt.await.unwrap_or_else(|e| Err(SourceError::NoAudio(e.to_string()))) }
            .boxed()
            .shared();
        let race = Race { ll, jio, yt };
        let (r, inner, id) = (race.clone(), Arc::downgrade(&self.inner), song.id.0.clone());
        tokio::spawn(async move {
            if let Some(ll) = &r.ll {
                ll.winner().await;
            }
            if let Some(jio) = &r.jio {
                jio.clone().await;
            }
            let _ = r.yt.clone().await;
            if let Some(inner) = inner.upgrade() {
                inner.races.lock().unwrap().remove(&id);
            }
        });
        race
    }

    /// The best copy better than `chosen` that answers later is sent on `better`, for the next play.
    fn offer_later(&self, song: &Song, r: &Race, chosen: &Stream) {
        let (r, song, rank, tx) = (
            r.clone(),
            song.clone(),
            quality_rank(Some(&chosen.origin)),
            self.inner.better.clone(),
        );
        tokio::spawn(async move {
            let mut best: Option<Stream> = None;
            let answers = [r.ll.as_ref().map(OrderedRace::winner), r.jio.clone()];
            for a in answers.into_iter().flatten() {
                if let Some(s) = a.await
                    && quality_rank(Some(&s.origin)) > best.as_ref().map_or(rank, |b| quality_rank(Some(&b.origin)))
                {
                    best = Some(s);
                }
            }
            if let Some(b) = best {
                let _ = tx.send((song, b));
            }
        });
    }

    /// A better copy of a song kept at quality `than` (an origin), or None. For a song already playing; YouTube is
    /// not asked. Nobody waits for this one, so the slow lossless servers get longer than a tap would give them.
    pub async fn find_better(&self, song: &Song, than: Option<&str>) -> Option<Stream> {
        if song.id.is_local() {
            return None;
        }
        let rank = quality_rank(than);
        let ll = (self.inner.lossless)();
        let ll = (!ll.is_empty() && rank < 3).then(|| {
            OrderedRace::new(
                ll.iter()
                    .map(|l| ask((l.find)(song.clone()), wait_of(&l.origin)))
                    .collect(),
            )
        });
        let jio = (self.jio_on() && rank < 2).then(|| spawned(ask((self.inner.saavn)(song.clone()), BACKGROUND_WAIT)));
        if let Some(ll) = ll
            && let Some(s) = ll.winner().await
        {
            return Some(s);
        }
        jio?.await
    }

    /// Bytes of `prefer` are already kept: ask that one first, then JioSaavn, the rest being YouTube.
    async fn carry_on(&self, song: &Song, prefer: &str, ll: Vec<Lossless>, jio_on: bool) -> Result<Stream> {
        if let Some(l) = ll.iter().find(|l| l.origin == prefer)
            && let Some(s) = ask((l.find)(song.clone()), WAIT).await
        {
            return Ok(s);
        }
        if jio_on && let Some(s) = ask((self.inner.saavn)(song.clone()), WAIT).await {
            return Ok(s);
        }
        (self.inner.youtube)(song.clone(), false).await
    }
}

/// An add-on's lookup is three calls of up to 20 s each: it gets a minute.
fn wait_of(origin: &str) -> Duration {
    if is_add_on_origin(Some(origin)) {
        ADDON_WAIT
    } else {
        BACKGROUND_WAIT
    }
}

/// The source's answer within `wait`, else None.
fn ask(source: BoxFuture<'static, Option<Stream>>, wait: Duration) -> BoxFuture<'static, Option<Stream>> {
    async move { timeout(wait, source).await.ok().flatten() }.boxed()
}

/// Runs on its own, whether or not anyone waits for it.
fn spawned(f: BoxFuture<'static, Option<Stream>>) -> Answer {
    let h = tokio::spawn(f);
    async move { h.await.ok().flatten() }.boxed().shared()
}

/// Whichever copy answers first. A YouTube failure counts only once nothing else has a copy.
async fn first_answer(r: &Race) -> Result<Stream> {
    let found = |a: Option<Answer>| async move { a?.await.map(Ok) };
    let mut all: FuturesUnordered<BoxFuture<'static, Option<Result<Stream>>>> = FuturesUnordered::new();
    all.push(found(r.ll.as_ref().map(OrderedRace::first)).boxed());
    all.push(found(r.jio.clone()).boxed());
    let r = r.clone();
    all.push(
        async move {
            match r.yt.clone().await {
                Ok(s) => Some(Ok(s)),
                Err(e) => {
                    let others = [r.ll.as_ref().map(OrderedRace::first), r.jio.clone()];
                    let any = future::join_all(others.into_iter().flatten())
                        .await
                        .into_iter()
                        .any(|a| a.is_some());
                    (!any).then_some(Err(e))
                }
            }
        }
        .boxed(),
    );
    while let Some(a) = all.next().await {
        if let Some(a) = a {
            return a;
        }
    }
    Err(SourceError::NoAudio("no source answered".into()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
