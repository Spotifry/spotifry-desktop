//! A borrowed view over a `serde_json::Value` for walking YouTube answers; every step is null-safe.
//! Adapts core/src/youtube/json.rs.

// The two unsafe casts rely on `repr(transparent)`; they keep the walker free of clones and lifetimes.
#![allow(unsafe_code)]

use serde_json::Value;

#[repr(transparent)]
#[derive(Clone, Debug)]
pub struct Json(pub Value);

static NULL: Json = Json(Value::Null);

impl Json {
    pub fn from_slice(bytes: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(bytes).map(Json).map_err(|e| e.to_string())
    }

    #[allow(clippy::should_implement_trait)] // the plain name reads best at call sites
    pub fn from_str(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map(Json).map_err(|e| e.to_string())
    }

    fn wrap(value: &Value) -> &Json {
        // SAFETY: Json is repr(transparent) over Value.
        unsafe { &*(value as *const Value as *const Json) }
    }

    pub fn get(&self, key: &str) -> &Json {
        self.0.get(key).map_or(&NULL, Self::wrap)
    }

    pub fn at(&self, index: usize) -> &Json {
        self.0.get(index).map_or(&NULL, Self::wrap)
    }

    pub fn exists(&self) -> bool {
        !self.0.is_null()
    }

    pub fn array(&self) -> &[Json] {
        match &self.0 {
            // SAFETY: Json is repr(transparent) over Value.
            Value::Array(a) => unsafe { std::slice::from_raw_parts(a.as_ptr() as *const Json, a.len()) },
            _ => &[],
        }
    }

    pub fn str(&self) -> Option<&str> {
        self.0.as_str()
    }

    pub fn string(&self) -> Option<String> {
        self.str().map(str::to_string)
    }

    pub fn bool(&self) -> Option<bool> {
        match &self.0 {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => n.as_i64().map(|v| v != 0),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match &self.0 {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn double(&self) -> Option<f64> {
        match &self.0 {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    /// `simpleText`, or the `runs[].text` pieces joined; a bare string reads as itself.
    pub fn text(&self) -> Option<String> {
        if let Some(s) = self.str() {
            return Some(s.to_string());
        }
        if let Some(s) = self.get("simpleText").str() {
            return Some(s.to_string());
        }
        let runs = self.get("runs").array();
        (!runs.is_empty()).then(|| runs.iter().filter_map(|r| r.get("text").str()).collect())
    }

    /// First value under `key` found depth-first, or null.
    pub fn find_key(&self, key: &str) -> &Json {
        match &self.0 {
            Value::Object(map) => {
                if let Some(v) = map.get(key) {
                    return Self::wrap(v);
                }
                map.values()
                    .map(|v| Self::wrap(v).find_key(key))
                    .find(|j| j.exists())
                    .unwrap_or(&NULL)
            }
            Value::Array(_) => self
                .array()
                .iter()
                .map(|v| v.find_key(key))
                .find(|j| j.exists())
                .unwrap_or(&NULL),
            _ => &NULL,
        }
    }
}
