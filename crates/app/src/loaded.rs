use crate::{LoadKey, LoadValue};
use std::cell::Cell;

const KEEP: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub enum Load<T> {
    Missing,
    Loading,
    Ready(T),
    Failed(String),
}

/// Fetched pages for this run. Only successes are kept (the 40 most recently read);
/// a failure stays until its key changes (a retry or a new run is a new key).
#[derive(Default)]
pub struct Loaded {
    ready: Vec<(LoadKey, LoadValue, Cell<u64>)>,
    loading: Vec<LoadKey>,
    failed: Vec<(LoadKey, String)>,
    clock: Cell<u64>,
}

impl Loaded {
    pub fn get(&self, key: &LoadKey) -> Load<&LoadValue> {
        if let Some((_, v, at)) = self.ready.iter().find(|(k, ..)| k == key) {
            self.clock.set(self.clock.get() + 1);
            at.set(self.clock.get());
            Load::Ready(v)
        } else if self.loading.contains(key) {
            Load::Loading
        } else if let Some((_, e)) = self.failed.iter().find(|(k, _)| k == key) {
            Load::Failed(e.clone())
        } else {
            Load::Missing
        }
    }

    /// True when the key was missing: the caller sends `Effect::Load(key)`.
    pub fn start(&mut self, key: &LoadKey) -> bool {
        if !matches!(self.get(key), Load::Missing) {
            return false;
        }
        self.loading.push(key.clone());
        true
    }

    pub fn finish(&mut self, key: LoadKey, result: Result<LoadValue, String>) {
        self.loading.retain(|k| *k != key);
        self.failed.retain(|(k, _)| *k != key);
        self.ready.retain(|(k, ..)| *k != key);
        match result {
            Ok(v) => {
                self.clock.set(self.clock.get() + 1);
                self.ready.push((key, v, Cell::new(self.clock.get())));
                if self.ready.len() > KEEP {
                    let oldest = (0..self.ready.len())
                        .min_by_key(|&i| self.ready[i].2.get())
                        .unwrap_or(0);
                    self.ready.remove(oldest);
                }
            }
            Err(e) => self.failed.push((key, e)),
        }
    }
}
