use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use tokio::sync::watch;

/// A role, person or channel: its id, and the name it had when last seen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// One server's rules: who is a DJ besides the owner, and where the bot answers (None = any channel).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServerRules {
    pub dj_roles: Vec<Named>,
    pub dj_people: Vec<Named>,
    pub only_channels: Option<Vec<Named>>,
}

impl ServerRules {
    pub fn is_dj(&self, user: &str, role_ids: &HashSet<String>, owners: &HashSet<String>) -> bool {
        !user.is_empty()
            && (owners.contains(user)
                || self.dj_people.iter().any(|p| p.id == user)
                || self.dj_roles.iter().any(|r| role_ids.contains(&r.id)))
    }

    /// "Only these" with none of its channels left on the server answers anywhere, so the bot never goes silent by accident.
    pub fn answers_in(&self, channel: &str, existing: &HashSet<String>) -> bool {
        let Some(only) = &self.only_channels else {
            return true;
        };
        if !only.iter().any(|c| existing.contains(&c.id)) {
            return true;
        }
        only.iter().any(|c| c.id == channel)
    }
}

// Field order is the file's key order.
#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(default)]
    roles: Vec<Named>,
    #[serde(default)]
    people: Vec<Named>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    channels: Option<Vec<Named>>,
}

impl From<Entry> for ServerRules {
    fn from(e: Entry) -> Self {
        ServerRules {
            dj_roles: e.roles,
            dj_people: e.people,
            only_channels: e.channels,
        }
    }
}

/// The rules of every server in `discord-bot-rules.json`. Not secret.
#[derive(Debug)]
pub struct RulesStore {
    file: PathBuf,
    all: Mutex<BTreeMap<String, ServerRules>>,
    changes: watch::Sender<u32>,
}

impl RulesStore {
    pub fn open(file: PathBuf) -> Self {
        let all = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str::<BTreeMap<String, Entry>>(&s).ok())
            .map(|m| m.into_iter().map(|(k, v)| (k, v.into())).collect())
            .unwrap_or_default();
        RulesStore {
            file,
            all: Mutex::new(all),
            changes: watch::channel(0).0,
        }
    }

    pub fn get(&self, server: &str) -> ServerRules {
        self.all.lock().unwrap().get(server).cloned().unwrap_or_default()
    }

    pub fn set(&self, server: &str, rules: ServerRules) {
        let mut all = self.all.lock().unwrap();
        if rules == ServerRules::default() {
            all.remove(server);
        } else {
            all.insert(server.into(), rules);
        }
        self.save(&all);
        self.changes.send_modify(|n| *n += 1);
    }

    /// Goes up on every `set`, so the page redraws.
    pub fn changes(&self) -> u32 {
        *self.changes.borrow()
    }

    pub fn subscribe(&self) -> watch::Receiver<u32> {
        self.changes.subscribe()
    }

    fn save(&self, all: &BTreeMap<String, ServerRules>) {
        let out: BTreeMap<&String, Entry> = all
            .iter()
            .map(|(k, r)| {
                let e = Entry {
                    roles: r.dj_roles.clone(),
                    people: r.dj_people.clone(),
                    channels: r.only_channels.clone(),
                };
                (k, e)
            })
            .collect();
        let Ok(text) = serde_json::to_string(&out) else { return };
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut tmp = self.file.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        if std::fs::write(&tmp, &text)
            .and_then(|_| std::fs::rename(&tmp, &self.file))
            .is_err()
        {
            let _ = std::fs::write(&self.file, &text);
            let _ = std::fs::remove_file(&tmp);
        }
    }
}
