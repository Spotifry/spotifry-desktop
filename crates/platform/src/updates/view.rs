use chrono::TimeZone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateAction {
    CheckNow,
    Update,
    Install,
    Restart,
    Nothing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateView {
    pub line: String,
    pub action: UpdateAction,
}

/// "Not checked yet", or when GitHub last answered in local time, e.g. "Checked 17 Dec, 09:12".
pub fn checked_text(ms: i64) -> String {
    if ms == 0 {
        return "Not checked yet".into();
    }
    match chrono::Local.timestamp_millis_opt(ms).single() {
        Some(t) => format!("Checked {}", t.format("%-d %b, %H:%M")),
        None => "Not checked yet".into(),
    }
}
