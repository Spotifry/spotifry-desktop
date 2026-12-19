//! Saves (and optionally copies to the Music folder) many songs at once.
use super::DownloadState;
use crate::source::BoxFuture;
use futures_util::future::join_all;
use model::{Song, SongId};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::{Mutex, broadcast, watch};

/// About how much room the songs take, in MB, rounded to ten (never under ten).
/// Lossless is about 7.5 MB a minute, normal about 1.2.
pub fn estimate_mb(songs: &[Song], lossless: bool) -> u32 {
    let minutes = songs.iter().map(|s| f64::from(s.duration_sec)).sum::<f64>() / 60.0;
    let mb = minutes * if lossless { 7.5 } else { 1.2 };
    ((mb / 10.0).round() as u32 * 10).max(10)
}

/// `to_save`: songs still to save. `already_saved`: how many were saved before. Local files are in neither.
#[derive(Debug, Clone, PartialEq)]
pub struct BulkPlan {
    pub to_save: Vec<Song>,
    pub already_saved: usize,
}

pub fn plan(songs: &[Song], saved_ids: &HashSet<String>) -> BulkPlan {
    let (saved, fresh): (Vec<_>, Vec<_>) = songs
        .iter()
        .filter(|s| !s.id.is_local())
        .cloned()
        .partition(|s| saved_ids.contains(&s.id.0));
    BulkPlan {
        to_save: fresh,
        already_saved: saved.len(),
    }
}

/// Warn only when Lossless is on and there is something to save.
pub fn should_warn(lossless: bool, to_save: usize) -> bool {
    lossless && to_save > 0
}

/// The one message when a bulk save ends. `retry`: the songs "Try again" saves again (empty: no button).
#[derive(Debug, Clone, PartialEq)]
pub struct BatchDone {
    pub text: String,
    pub retry: Vec<Song>,
}

fn noun(n: usize) -> &'static str {
    if n == 1 { "song" } else { "songs" }
}

type SaveFn = Arc<dyn Fn(Song, bool) -> BoxFuture<'static, ()> + Send + Sync>;
type EndStateFn = Arc<dyn Fn(&SongId) -> BoxFuture<'static, DownloadState> + Send + Sync>;
type ExportFn = Arc<dyn Fn(Song) -> BoxFuture<'static, Option<PathBuf>> + Send + Sync>;

#[derive(Clone)]
pub struct BulkSave {
    rt: tokio::runtime::Handle,
    save: SaveFn,
    end_state: EndStateFn,
    exporter: ExportFn,
    done: broadcast::Sender<BatchDone>,
    to_copy: Arc<watch::Sender<HashSet<String>>>,
    /// One copy at a time: each reads and writes a whole file.
    copying: Arc<Mutex<()>>,
}

impl BulkSave {
    pub fn new(rt: tokio::runtime::Handle, save: SaveFn, end_state: EndStateFn, exporter: ExportFn) -> Self {
        Self {
            rt,
            save,
            end_state,
            exporter,
            done: broadcast::channel(4).0,
            to_copy: Arc::new(watch::channel(HashSet::new()).0),
            copying: Arc::new(Mutex::new(())),
        }
    }

    pub fn batch_done(&self) -> broadcast::Receiver<BatchDone> {
        self.done.subscribe()
    }

    /// Ids of songs in a running copy batch that still wait to be saved and copied.
    pub fn to_copy(&self) -> watch::Receiver<HashSet<String>> {
        self.to_copy.subscribe()
    }

    /// Starts at once, in the background. Returns the message to show now.
    pub fn start(&self, songs: Vec<Song>, saved_ids: &HashSet<String>, export: bool, normal_quality: bool) -> String {
        let p = plan(&songs, saved_ids);
        let (n, m) = (p.to_save.len(), p.already_saved);
        let saved: Vec<Song> = songs
            .into_iter()
            .filter(|s| !s.id.is_local() && saved_ids.contains(&s.id.0))
            .collect();
        let ids: HashSet<String> = if export {
            p.to_save.iter().chain(&saved).map(|s| s.id.0.clone()).collect()
        } else {
            HashSet::new()
        };
        self.to_copy.send_modify(|set| set.extend(ids.iter().cloned()));

        let this = self.clone();
        self.rt.spawn(async move {
            let copied = Arc::new(AtomicU32::new(0));
            let not_copied = Arc::new(AtomicU32::new(0));
            let copy = {
                let this = this.clone();
                let (copied, not_copied) = (copied.clone(), not_copied.clone());
                move |s: Song| {
                    let (this, copied, not_copied) = (this.clone(), copied.clone(), not_copied.clone());
                    async move {
                        let id = s.id.0.clone();
                        let ok = {
                            let _one = this.copying.lock().await;
                            (this.exporter)(s).await.is_some()
                        };
                        (if ok { &copied } else { &not_copied }).fetch_add(1, Ordering::SeqCst);
                        this.to_copy.send_modify(|set| {
                            set.remove(&id);
                        });
                    }
                }
            };
            let old_copies = join_all(saved.into_iter().filter(|_| export).map(&copy));
            // each song is copied as soon as its own save ends, not after the whole batch
            let saves = join_all(p.to_save.into_iter().map(|s| {
                let (this, copy) = (this.clone(), copy.clone());
                async move {
                    (this.save)(s.clone(), normal_quality).await;
                    let end = (this.end_state)(&s.id).await;
                    if export && end == DownloadState::Saved {
                        copy(s.clone()).await;
                    }
                    (s, end)
                }
            }));
            let (_, ends) = tokio::join!(old_copies, saves);
            this.to_copy.send_modify(|set| set.retain(|i| !ids.contains(i)));

            let failed: Vec<Song> = ends
                .iter()
                .filter(|(_, e)| matches!(e, DownloadState::Failed(_)))
                .map(|(s, _)| s.clone())
                .collect();
            let saved_now = ends.iter().filter(|(_, e)| *e == DownloadState::Saved).count();
            let (copied, not_copied) = (
                copied.load(Ordering::SeqCst) as usize,
                not_copied.load(Ordering::SeqCst) as usize,
            );
            let msg = if !failed.is_empty() {
                Some((format!("{} {} didn’t save", failed.len(), noun(failed.len())), failed))
            } else if export && copied > 0 {
                Some((format!("{copied} {} copied to your Music folder", noun(copied)), vec![]))
            } else if export && not_copied > 0 {
                // not in the mockup: a silent failed export would look like it worked
                Some((
                    format!("Couldn't copy {not_copied} {} to your Music folder", noun(not_copied)),
                    vec![],
                ))
            } else if !export && saved_now > 0 {
                Some((format!("{saved_now} {} saved", noun(saved_now)), vec![]))
            } else {
                None // all cancelled, or nothing to do
            };
            if let Some((text, retry)) = msg {
                let _ = this.done.send(BatchDone { text, retry });
            }
        });

        if n == 0 {
            format!("{m} already saved.")
        } else if m == 0 {
            format!("Saving {n} {}.", noun(n))
        } else {
            format!(
                "Saving {n} {}. {m} {} already saved.",
                noun(n),
                if m == 1 { "was" } else { "were" }
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use tokio::sync::Notify;

    fn song_secs(secs: u32) -> Song {
        Song {
            id: SongId("x".into()),
            title: "T".into(),
            artist: "A".into(),
            duration_sec: secs,
            thumbnail_url: None,
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: None,
        }
    }

    fn song(id: &str) -> Song {
        Song {
            id: SongId(id.into()),
            ..song_secs(100)
        }
    }

    type Log = Arc<StdMutex<Vec<String>>>;

    fn bulk(saved: Log, exported: Log, gate: Option<Arc<Notify>>, end: DownloadState, export_ok: bool) -> BulkSave {
        BulkSave::new(
            tokio::runtime::Handle::current(),
            Arc::new(move |s, _| {
                let (saved, gate) = (saved.clone(), gate.clone());
                Box::pin(async move {
                    if let Some(g) = gate {
                        g.notified().await;
                    }
                    saved.lock().unwrap().push(s.id.0);
                })
            }),
            Arc::new(move |_| {
                let end = end.clone();
                Box::pin(async move { end })
            }),
            Arc::new(move |s| {
                let exported = exported.clone();
                Box::pin(async move {
                    exported.lock().unwrap().push(s.id.0);
                    export_ok.then(|| PathBuf::from("x"))
                })
            }),
        )
    }

    fn sorted(l: &Log) -> Vec<String> {
        let mut v = l.lock().unwrap().clone();
        v.sort();
        v
    }

    #[test]
    fn sizes_and_messages() {
        assert_eq!(estimate_mb(&[song_secs(240)], true), 30);
        assert_eq!(estimate_mb(&[song_secs(60)], false), 10);
        assert!(should_warn(true, 1) && !should_warn(true, 0) && !should_warn(false, 5));
    }

    #[test]
    fn plan_leaves_out_local_songs() {
        let p = plan(
            &[song("a"), song("b"), song("local:/m.mp3")],
            &HashSet::from(["a".to_string()]),
        );
        assert_eq!((p.to_save.len(), p.already_saved), (1, 1));
    }

    #[tokio::test]
    async fn with_copy_every_song_is_exported_including_one_saved_before() {
        let (saved, exported) = (Log::default(), Log::default());
        let b = bulk(saved.clone(), exported.clone(), None, DownloadState::Saved, true);
        let mut rx = b.batch_done();
        let text = b.start(
            vec![song("a"), song("b"), song("c")],
            &HashSet::from(["a".into()]),
            true,
            false,
        );
        assert_eq!(text, "Saving 2 songs. 1 was already saved.");
        assert_eq!(rx.recv().await.unwrap().text, "3 songs copied to your Music folder");
        assert_eq!(sorted(&saved), ["b", "c"]);
        assert_eq!(sorted(&exported), ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn to_copy_holds_the_batch_while_it_runs_and_is_empty_after() {
        let gate = Arc::new(Notify::new());
        let b = bulk(
            Log::default(),
            Log::default(),
            Some(gate.clone()),
            DownloadState::Saved,
            true,
        );
        let mut rx = b.batch_done();
        b.start(vec![song("a"), song("b")], &HashSet::from(["a".into()]), true, false);
        assert_eq!(*b.to_copy().borrow(), HashSet::from(["a".to_string(), "b".to_string()]));
        gate.notify_one();
        rx.recv().await.unwrap();
        assert!(b.to_copy().borrow().is_empty());
        b.start(vec![song("c")], &HashSet::new(), false, false);
        assert!(b.to_copy().borrow().is_empty());
    }

    #[tokio::test]
    async fn start_texts() {
        let b = bulk(Log::default(), Log::default(), None, DownloadState::Idle, true);
        let none = HashSet::new();
        assert_eq!(
            b.start(vec![song("a")], &HashSet::from(["a".into()]), false, false),
            "1 already saved."
        );
        assert_eq!(b.start(vec![song("a")], &none, false, false), "Saving 1 song.");
        assert_eq!(
            b.start(vec![song("a"), song("b")], &none, false, false),
            "Saving 2 songs."
        );
        assert_eq!(
            b.start(
                vec![song("a"), song("b")],
                &HashSet::from(["a".into(), "b".into()]),
                false,
                false
            ),
            "2 already saved."
        );
        assert_eq!(
            b.start(
                vec![song("a"), song("b"), song("c")],
                &HashSet::from(["a".into(), "b".into()]),
                false,
                false
            ),
            "Saving 1 song. 2 were already saved."
        );
    }

    #[tokio::test]
    async fn end_messages() {
        let cases = [
            (DownloadState::Failed("x".into()), false, true, "2 songs didn’t save", 2),
            (
                DownloadState::Saved,
                true,
                false,
                "Couldn't copy 2 songs to your Music folder",
                0,
            ),
            (DownloadState::Saved, false, true, "2 songs saved", 0),
        ];
        for (end, export, export_ok, text, retry) in cases {
            let b = bulk(Log::default(), Log::default(), None, end, export_ok);
            let mut rx = b.batch_done();
            b.start(vec![song("a"), song("b")], &HashSet::new(), export, false);
            let d = rx.recv().await.unwrap();
            assert_eq!((d.text.as_str(), d.retry.len()), (text, retry));
        }
        // all cancelled: no message
        let b = bulk(Log::default(), Log::default(), None, DownloadState::Idle, true);
        let mut rx = b.batch_done();
        b.start(vec![song("a")], &HashSet::new(), false, false);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(rx.try_recv().is_err());
    }
}
