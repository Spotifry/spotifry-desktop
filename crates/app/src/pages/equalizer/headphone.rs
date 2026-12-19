//! The Headphone correction tab: find a headphone in the AutoEq list and fit its measurement onto the ten bands.

use super::text::correction_label;
use crate::AppCx;
use crate::pages::kit::{Job, action, kicker};
use async_trait::async_trait;
use audio::autoeq::{AUTOEQ_PREFIX, AutoEqError, AutoEqFit, bad_file_text, fit_autoeq, result_text};
use audio::settings::keys::EQ_BEFORE;
use audio::settings::{apply_eq_correction, restore_eq_before};
use audio::{Prefs, SoundSettings};
use engine::widgets::{FieldOpts, text_field};
use engine::{Cursor, El, Role, Side, TextStyle, Ui, col, div, icon, id, row, sub, text as words};
use sources::SourceError;
use sources::autoeq::{AutoEqCurve, AutoEqEntry, search_autoeq};
use std::sync::Arc;

const MAX_RESULTS: usize = 30;
const LOAD_FAILED: &str = "Couldn't load the headphone list. Check your connection and try again.";

/// Where the list and the measurements come from: the real AutoEq source, or a fake in tests.
#[async_trait]
pub trait Measurements: Send + Sync {
    async fn index(&self) -> Result<Vec<AutoEqEntry>, SourceError>;
    async fn curve(&self, e: &AutoEqEntry) -> Result<AutoEqCurve, SourceError>;
}

#[async_trait]
impl Measurements for sources::Sources {
    async fn index(&self) -> Result<Vec<AutoEqEntry>, SourceError> {
        self.autoeq.index().await
    }
    async fn curve(&self, e: &AutoEqEntry) -> Result<AutoEqCurve, SourceError> {
        self.autoeq.curve(e).await
    }
}

fn source(cx: &AppCx) -> Option<Arc<dyn Measurements>> {
    cx.real.clone().map(|r| r as Arc<dyn Measurements>)
}

#[derive(Debug)]
pub enum FitError {
    Fetch(SourceError),
    Fit(AutoEqError),
}

pub fn more_line(n: usize) -> Option<String> {
    (n > MAX_RESULTS).then(|| format!("{} more. Type more of the name to narrow it down.", n - MAX_RESULTS))
}

pub fn fit_failure(e: &FitError, name: &str) -> String {
    match e {
        FitError::Fetch(SourceError::Network(_)) => {
            format!("Couldn't get the measurement for {name}. Check your connection and try again.")
        }
        _ => bad_file_text(name),
    }
}

type Seen = (Option<String>, [i32; 10], bool);
type Found = (String, Vec<AutoEqEntry>);

enum List {
    Loading(Job<Result<Vec<AutoEqEntry>, SourceError>>),
    Failed,
    Ready(Arc<Vec<AutoEqEntry>>),
}

enum Fit {
    Idle,
    Running {
        name: String,
        shown: String,
        seen: Seen,
        job: Job<Result<AutoEqFit, FitError>>,
    },
    Done {
        name: String,
        fit: AutoEqFit,
    },
    Failed(String),
}

pub struct HeadphoneTab {
    src: Option<Arc<dyn Measurements>>,
    list: Option<List>,
    query: String,
    search: Option<Job<Found>>,
    found: Option<Found>,
    fit: Fit,
}

impl HeadphoneTab {
    pub fn new(cx: &AppCx) -> Self {
        Self::with_source(source(cx))
    }

    pub fn with_source(src: Option<Arc<dyn Measurements>>) -> Self {
        Self {
            src,
            list: None,
            query: String::new(),
            search: None,
            found: None,
            fit: Fit::Idle,
        }
    }

    fn load(&mut self, cx: &AppCx) {
        self.list = Some(match self.src.clone() {
            Some(src) => List::Loading(Job::spawn(cx, async move { src.index().await })),
            None => List::Failed,
        });
    }

    fn search(&mut self, cx: &AppCx) {
        if let Some(List::Ready(all)) = &self.list {
            let (all, q) = (all.clone(), self.query.clone());
            self.search = Some(Job::spawn(cx, async move {
                let hits = search_autoeq(&all, &q);
                (q, hits)
            }));
        }
    }

    fn pick(&mut self, cx: &AppCx, e: AutoEqEntry) {
        let Some(src) = self.src.clone() else { return };
        let s = cx.sound();
        let seen = (s.eq_preset.clone(), s.eq_levels_mb, s.eq_on);
        let shown = e.name.clone();
        let job = Job::spawn(cx, async move {
            let c = src.curve(&e).await.map_err(FitError::Fetch)?;
            fit_autoeq(&c.hz, &c.raw, &c.target).map_err(FitError::Fit)
        });
        self.fit = Fit::Running {
            name: format!("{AUTOEQ_PREFIX}{shown}"),
            shown,
            seen,
            job,
        };
    }

    /// The answer of a fit: applied only if the equalizer is still as it was when the headphone was picked.
    fn land(&mut self, cx: &mut AppCx, res: Result<AutoEqFit, FitError>) {
        let Fit::Running { name, shown, seen, .. } = std::mem::replace(&mut self.fit, Fit::Idle) else {
            return;
        };
        match res {
            Ok(fit) => {
                let s = cx.sound().clone();
                let out = apply_eq_correction(&mut cx.prefs(), &s, &name, fit.levels_mb, (&seen.0, &seen.1, seen.2));
                if let Some(out) = out {
                    cx.set_sound(out, false);
                    self.fit = Fit::Done { name, fit };
                }
            }
            Err(e) => self.fit = Fit::Failed(fit_failure(&e, &shown)),
        }
    }

    fn poll(&mut self, cx: &mut AppCx) {
        if let Some(List::Loading(job)) = &mut self.list
            && let Some(r) = job.take()
        {
            self.list = Some(match r {
                Ok(v) => List::Ready(Arc::new(v)),
                Err(_) => List::Failed,
            });
            self.search(cx);
        }
        if let Some(r) = self.search.as_mut().and_then(|j| j.take()) {
            self.found = Some(r);
        }
        let got = match &mut self.fit {
            Fit::Running { job, .. } => job.take(),
            _ => None,
        };
        if let Some(r) = got {
            self.land(cx, r);
        }
    }
}

/// `name` split around the first (case-blind) place `typed` appears in it, for underlining what was typed.
fn split_typed<'n>(name: &'n str, typed: &str) -> (&'n str, &'n str, &'n str) {
    let typed = typed.trim();
    let (lo, t) = (name.to_lowercase(), typed.to_lowercase());
    // lowercasing can change lengths; only trust a match whose bytes line up
    match lo.find(&t).filter(|_| !t.is_empty() && lo.len() == name.len()) {
        Some(i) => (&name[..i], &name[i..i + t.len()], &name[i + t.len()..]),
        None => (name, "", ""),
    }
}

fn active_name(s: &SoundSettings) -> Option<&str> {
    s.eq_preset.as_deref()?.strip_prefix(AUTOEQ_PREFIX)
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, tab: &mut HeadphoneTab) -> El<'a> {
    let th = *ui.theme();
    let me = id("equalizer.headphone");
    if tab.list.is_none() {
        tab.load(cx);
    }
    tab.poll(cx);
    let s = cx.sound().clone();
    let ink = |a: f32| th.ink(a);

    // the correction in force
    let mut top = col();
    if let Some(name) = active_name(&s) {
        let before = cx.prefs().get_string(EQ_BEFORE).is_some();
        let act = sub(me, 2);
        if ui.clicked(act) {
            let n = restore_eq_before(&mut cx.prefs(), &s);
            cx.set_sound(n, false);
        }
        let result = match &tab.fit {
            Fit::Done { name: n, fit } if s.eq_preset.as_deref() == Some(n) => Some(result_text(fit)),
            _ => None,
        };
        let left = if s.eq_on {
            col().child(kicker("Correcting for")).child(words(
                name.to_string(),
                TextStyle::manrope(22.0, 800).color(ink(1.0)).lines(1),
            ))
        } else {
            col().child(words(
                format!("Equalizer is off. Turn it on to correct for {name}."),
                TextStyle::albert(14.0, 400).color(ink(0.7)),
            ))
        };
        top = top.child(
            row()
                .gap(20.0)
                .child(col().grow(1.0).min_w(0.0).child(left).child_opt(
                    result.map(|r| words(r, TextStyle::albert(13.0, 400).color(ink(0.55))).margin(6.0, 0.0, 0.0, 0.0)),
                ))
                .child(
                    row()
                        .id(act)
                        .role(Role::Button)
                        .label(correction_label(before, s.eq_on))
                        .cursor(Cursor::Pointer)
                        .no_shrink()
                        .child(action(correction_label(before, s.eq_on), false)),
                ),
        );
    }

    // the search field
    let field = sub(me, 1);
    let mut typed = tab.query.clone();
    let opts = FieldOpts {
        placeholder: "Headphone model",
        style: TextStyle::albert(17.0, 500).color(ink(1.0)),
        ..Default::default()
    };
    let (input, out) = text_field(ui, field, &mut typed, opts);
    if out.changed {
        tab.query = typed;
        tab.search(cx);
    }
    let find = row()
        .align_center()
        .gap(14.0)
        .margin(22.0, 0.0, 0.0, 0.0)
        .pad(0.0, 0.0, 12.0, 0.0)
        .w_full()
        .hairline(Side::Bottom, ink(0.2))
        .child(icon("search", 18.0, ink(0.5)))
        .child(div().grow(1.0).min_w(0.0).child(input));

    let note = |t: String| words(t, TextStyle::albert(14.0, 400).color(ink(0.55))).margin(16.0, 0.0, 0.0, 0.0);
    let mut body = col();
    let busy = matches!(tab.fit, Fit::Running { .. });
    let mut pick = None;
    match &tab.list {
        Some(List::Failed) => {
            let again = sub(me, 3);
            if ui.clicked(again) {
                tab.load(cx);
            }
            body = body.child(note(LOAD_FAILED.into())).child(
                row()
                    .id(again)
                    .role(Role::Button)
                    .label("Try again")
                    .cursor(Cursor::Pointer)
                    .margin(8.0, 0.0, 0.0, 0.0)
                    .child(action("Try again", false)),
            );
        }
        Some(List::Loading(_)) | None => body = body.child(note("Loading the headphone list…".into())),
        Some(List::Ready(_)) => {
            let q = tab.query.trim().to_string();
            if q.is_empty() {
                body = body.child(note(
                    r#"Type part of the model name, like "HD 600" or "WH-1000XM5"."#.into(),
                ));
            } else if let Some((fq, hits)) = &tab.found {
                if hits.is_empty() && *fq == tab.query {
                    body = body.child(note("No headphone with that name in the list.".into()));
                }
                let mut picked = None;
                for (i, e) in hits.iter().take(MAX_RESULTS).enumerate() {
                    let rid = sub(me, 1000 + i as u64);
                    if !busy && ui.clicked(rid) {
                        picked = Some(e.clone());
                    }
                    let on = active_name(&s) == Some(e.name.as_str());
                    let colr = if on { th.accent } else { ink(1.0) };
                    let st = TextStyle::albert(15.0, 600).color(colr).lines(1);
                    let (a, m, z) = split_typed(&e.name, &q);
                    let mut name = row().align_center().min_w(0.0).child(words(a.to_string(), st.clone()));
                    if !m.is_empty() {
                        name = name.child(
                            row()
                                .hairline(Side::Bottom, colr)
                                .child(words(m.to_string(), st.clone())),
                        );
                    }
                    name = name.child(words(z.to_string(), st));
                    let mut r = row()
                        .id(rid)
                        .role(Role::Button)
                        .label(e.name.clone())
                        .align_center()
                        .gap(16.0)
                        .pad(12.0, 0.0, 12.0, 0.0)
                        .hairline(Side::Bottom, ink(0.06))
                        .child(div().grow(1.0).min_w(0.0).child(name))
                        .child(
                            words(e.source_label(), TextStyle::albert(13.0, 400).color(ink(0.5)).lines(1)).no_shrink(),
                        );
                    if !busy {
                        r = r.cursor(Cursor::Pointer);
                    }
                    body = body.child(r);
                }
                if let Some(m) = more_line(hits.len()) {
                    body = body.child(note(m));
                }
                if let Some(e) = picked {
                    pick = Some(e);
                }
            }
        }
    }

    if let Some(e) = pick {
        tab.pick(cx, e);
    }
    let status = match &tab.fit {
        Fit::Running { shown, .. } => Some(format!("Fitting {shown}…")),
        Fit::Failed(m) => Some(m.clone()),
        _ => None,
    };
    col()
        .child(top)
        .child(find)
        .child_opt(status.map(&note))
        .child(body)
        .child(
            words(
                "Measurements by the AutoEq project, fitted to the ten bands here. Needs a connection to load the list and to pick a headphone.",
                TextStyle::albert(13.0, 400).color(ink(0.45)),
            )
            .margin(26.0, 0.0, 0.0, 0.0),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn entry(n: &str) -> AutoEqEntry {
        AutoEqEntry {
            name: n.into(),
            source: "x".into(),
            rig: None,
            path: "p".into(),
        }
    }

    #[test]
    fn more_line_words() {
        assert_eq!(
            more_line(31),
            Some("1 more. Type more of the name to narrow it down.".into())
        );
        assert_eq!(more_line(30), None);
    }

    #[test]
    fn failure_words() {
        let bad = "The measurement for HD 600 isn't available or can't be read. Try another result.";
        assert_eq!(
            fit_failure(&FitError::Fit(AutoEqError::BadFile("x".into())), "HD 600"),
            bad
        );
        assert_eq!(
            fit_failure(&FitError::Fetch(SourceError::Network("x".into())), "HD 600"),
            "Couldn't get the measurement for HD 600. Check your connection and try again."
        );
        assert_eq!(
            fit_failure(&FitError::Fetch(SourceError::Parse("x".into())), "HD 600"),
            bad
        );
    }

    #[test]
    fn typed_part_is_split() {
        assert_eq!(split_typed("Sony WH-1000XM4", "wh-1000xm"), ("Sony ", "WH-1000XM", "4"));
        assert_eq!(split_typed("HD 600", "hd600"), ("HD 600", "", ""));
    }

    fn fit() -> AutoEqFit {
        AutoEqFit {
            levels_mb: [100; 10],
            error_before_db: 4.0,
            error_after_db: 1.0,
            peak_boost_db: 0.0,
        }
    }

    #[test]
    fn stale_fit_is_dropped() {
        testkit::with_fake_cx(|cx| {
            let mut tab = HeadphoneTab::with_source(None);
            // the equalizer was on "Rock" when the headphone was picked; now it is not
            let job = Job::spawn(cx, async { Ok(fit()) });
            tab.fit = Fit::Running {
                name: "AutoEq: HD 600".into(),
                shown: "HD 600".into(),
                seen: (Some("Rock".into()), [0; 10], true),
                job,
            };
            tab.land(cx, Ok(fit()));
            assert!(matches!(tab.fit, Fit::Idle));
            assert!(cx.prefs().get_string(EQ_BEFORE).is_none());
        });
    }

    #[test]
    fn fresh_fit_lands() {
        testkit::with_fake_cx(|cx| {
            let mut tab = HeadphoneTab::with_source(None);
            let s = cx.sound().clone();
            let job = Job::spawn(cx, async { Ok(fit()) });
            tab.fit = Fit::Running {
                name: "AutoEq: HD 600".into(),
                shown: "HD 600".into(),
                seen: (s.eq_preset.clone(), s.eq_levels_mb, s.eq_on),
                job,
            };
            tab.land(cx, Ok(fit()));
            assert!(matches!(tab.fit, Fit::Done { .. }));
        });
    }

    #[test]
    fn no_result_waits_for_its_own_search() {
        testkit::with_fake_cx(|cx| {
            let mut tab = HeadphoneTab::with_source(None);
            tab.list = Some(List::Ready(Arc::new(vec![entry("HD 600")])));
            tab.query = "hd 6".into();
            tab.found = Some(("hd".into(), vec![]));
            let mut ui = engine::testing::ui_only();
            let _ = view(&mut ui, cx, &mut tab);
            // the answer for "hd" is old, so the page still waits and shows no "No headphone" line
            assert_ne!(tab.found.as_ref().map(|f| f.0.as_str()), Some("hd 6"));
        });
    }

    #[test]
    fn view_builds_offline() {
        testkit::with_fake_cx(|cx| {
            let mut tab = HeadphoneTab::new(cx);
            let mut ui = engine::testing::ui_only();
            let _ = view(&mut ui, cx, &mut tab);
            assert!(matches!(tab.list, Some(List::Failed)));
        });
    }
}
