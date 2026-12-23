//! Typed settings file in the Kotlin app's shape: `{"key": {"type": T, "value": V}}`.
//! Entries this app cannot read are kept as `Raw` and written back unchanged.

use crate::Result;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

#[derive(Clone, Debug, PartialEq)]
pub enum PrefValue {
    Bool(bool),
    Int(i32),
    Long(i64),
    Float(f32),
    Str(String),
    Set(Vec<String>),
    Raw(Value),
}

impl PrefValue {
    pub fn type_name(&self) -> &'static str {
        match self {
            PrefValue::Bool(_) => "boolean",
            PrefValue::Int(_) => "int",
            PrefValue::Long(_) => "long",
            PrefValue::Float(_) => "float",
            PrefValue::Str(_) => "string",
            PrefValue::Set(_) => "set",
            PrefValue::Raw(_) => "raw",
        }
    }

    fn parse(raw: &Value) -> PrefValue {
        let parsed = (|| {
            let obj = raw.as_object()?;
            let v = obj.get("value")?;
            Some(match obj.get("type")?.as_str()? {
                "boolean" => PrefValue::Bool(v.as_bool()?),
                "int" => PrefValue::Int(i32::try_from(v.as_i64()?).ok()?),
                "long" => PrefValue::Long(v.as_i64()?),
                "float" => PrefValue::Float(v.as_f64()? as f32),
                "string" => PrefValue::Str(v.as_str()?.to_string()),
                "set" => {
                    let mut out: Vec<String> = Vec::new();
                    for item in v.as_array()? {
                        let s = item.as_str()?;
                        if !out.iter().any(|o| o == s) {
                            out.push(s.to_string());
                        }
                    }
                    PrefValue::Set(out)
                }
                _ => return None,
            })
        })();
        parsed.unwrap_or_else(|| PrefValue::Raw(raw.clone()))
    }

    fn to_json(&self) -> Value {
        let (t, v) = match self {
            PrefValue::Raw(r) => return r.clone(),
            PrefValue::Bool(b) => ("boolean", json!(b)),
            PrefValue::Int(i) => ("int", json!(i)),
            PrefValue::Long(l) => ("long", json!(l)),
            // Kotlin writes v.toDouble(); json! turns a non-finite number into null.
            PrefValue::Float(f) => ("float", json!(f64::from(*f))),
            PrefValue::Str(s) => ("string", json!(s)),
            PrefValue::Set(s) => ("set", json!(s)),
        };
        json!({"type": t, "value": v})
    }
}

struct Inner {
    path: Option<PathBuf>,
    map: BTreeMap<String, PrefValue>,
}

#[derive(Clone)]
pub struct PrefsFile {
    inner: Arc<Mutex<Inner>>,
    tick: Arc<watch::Sender<u64>>,
}

impl PrefsFile {
    pub fn open(path: PathBuf) -> PrefsFile {
        let mut map = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(obj)) => {
                    map = obj.iter().map(|(k, v)| (k.clone(), PrefValue::parse(v))).collect();
                }
                _ => {
                    let mut broken = path.clone().into_os_string();
                    broken.push(".broken");
                    if let Err(e) = std::fs::rename(&path, &broken) {
                        log::warn!("could not move aside {}: {e}", path.display());
                    }
                }
            }
        }
        Self::with(Some(path), map)
    }

    pub fn in_memory() -> PrefsFile {
        Self::with(None, BTreeMap::new())
    }

    fn with(path: Option<PathBuf>, map: BTreeMap<String, PrefValue>) -> PrefsFile {
        PrefsFile {
            inner: Arc::new(Mutex::new(Inner { path, map })),
            tick: Arc::new(watch::channel(0).0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, key: &str) -> Option<PrefValue> {
        self.lock().map.get(key).cloned()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.lock().map.contains_key(key)
    }

    pub fn all(&self) -> BTreeMap<String, PrefValue> {
        self.lock().map.clone()
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        match self.get(key) {
            Some(PrefValue::Bool(b)) => b,
            _ => default,
        }
    }

    pub fn get_int(&self, key: &str, default: i32) -> i32 {
        match self.get(key) {
            Some(PrefValue::Int(i)) => i,
            _ => default,
        }
    }

    pub fn get_long(&self, key: &str, default: i64) -> i64 {
        match self.get(key) {
            Some(PrefValue::Long(l)) => l,
            _ => default,
        }
    }

    pub fn get_float(&self, key: &str, default: f32) -> f32 {
        match self.get(key) {
            Some(PrefValue::Float(f)) => f,
            _ => default,
        }
    }

    pub fn get_string(&self, key: &str) -> Option<String> {
        match self.get(key) {
            Some(PrefValue::Str(s)) => Some(s),
            _ => None,
        }
    }

    pub fn get_set(&self, key: &str) -> Option<Vec<String>> {
        match self.get(key) {
            Some(PrefValue::Set(s)) => Some(s),
            _ => None,
        }
    }

    pub fn edit(&self) -> PrefsEdit {
        PrefsEdit {
            file: self.clone(),
            ops: Vec::new(),
        }
    }

    /// Reads and writes under one lock, so an edit made at the same moment isn't lost. Memory first, then disk;
    /// on a disk error memory keeps the new values.
    pub(crate) fn update(&self, f: impl FnOnce(&mut BTreeMap<String, PrefValue>)) -> Result<()> {
        let mut inner = self.lock();
        f(&mut inner.map);
        let saved = match &inner.path {
            Some(p) => save(p, &inner.map),
            None => Ok(()),
        };
        drop(inner);
        self.tick.send_modify(|n| *n += 1);
        saved
    }

    /// Changes a stored JSON list in place, keeping the entries `change` leaves alone exactly as they are.
    pub(crate) fn change_list(&self, key: &str, change: impl FnOnce(&mut Vec<Value>)) {
        let done = self.update(|map| match crate::sync::stored_list(map, key) {
            Some(mut list) => {
                change(&mut list);
                map.insert(key.into(), PrefValue::Str(Value::Array(list).to_string()));
            }
            // replacing it would look like the user removed every entry
            None => log::warn!("the stored {key} can't be read, so it stays as it is"),
        });
        if let Err(e) = done {
            log::warn!("could not save settings: {e}");
        }
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.tick.subscribe()
    }
}

enum Op {
    Put(String, PrefValue),
    Remove(String),
    Clear,
}

pub struct PrefsEdit {
    file: PrefsFile,
    ops: Vec<Op>,
}

impl PrefsEdit {
    pub fn put(mut self, key: &str, v: PrefValue) -> Self {
        self.ops.push(Op::Put(key.to_string(), v));
        self
    }
    pub fn put_bool(self, key: &str, v: bool) -> Self {
        self.put(key, PrefValue::Bool(v))
    }
    pub fn put_int(self, key: &str, v: i32) -> Self {
        self.put(key, PrefValue::Int(v))
    }
    pub fn put_long(self, key: &str, v: i64) -> Self {
        self.put(key, PrefValue::Long(v))
    }
    pub fn put_float(self, key: &str, v: f32) -> Self {
        self.put(key, PrefValue::Float(v))
    }
    /// `None` removes the key.
    pub fn put_string(self, key: &str, v: Option<&str>) -> Self {
        match v {
            Some(s) => self.put(key, PrefValue::Str(s.to_string())),
            None => self.remove(key),
        }
    }
    pub fn put_set(self, key: &str, v: &[String]) -> Self {
        self.put(key, PrefValue::Set(v.to_vec()))
    }
    pub fn remove(mut self, key: &str) -> Self {
        self.ops.push(Op::Remove(key.to_string()));
        self
    }
    pub fn clear(mut self) -> Self {
        self.ops.push(Op::Clear);
        self
    }

    pub fn commit(self) -> Result<()> {
        self.file.update(|map| {
            for op in self.ops {
                match op {
                    Op::Put(k, v) => _ = map.insert(k, v),
                    Op::Remove(k) => _ = map.remove(&k),
                    Op::Clear => map.clear(),
                }
            }
        })
    }
}

fn save(path: &std::path::Path, map: &BTreeMap<String, PrefValue>) -> Result<()> {
    use std::io::Write;
    let obj: Map<String, Value> = map.iter().map(|(k, v)| (k.clone(), v.to_json())).collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(Value::Object(obj).to_string().as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    Ok(())
}
