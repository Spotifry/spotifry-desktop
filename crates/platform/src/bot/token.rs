use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::io::Write;
use std::path::PathBuf;

/// Trims, drops a leading "bot " and removes every space and line break (pasted tokens often wrap).
pub fn clean_token(raw: &str) -> String {
    let t = raw.trim();
    let t = match t.get(..3) {
        Some(p) if p.eq_ignore_ascii_case("bot") && t[3..].starts_with(char::is_whitespace) => &t[3..],
        _ => t,
    };
    t.split_whitespace().collect()
}

/// The bot's id: the first part of the token is it in base64.
pub fn bot_id_of(token: &str) -> Option<String> {
    let first = token.split('.').next()?.trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD.decode(first).ok()?;
    let id = String::from_utf8(bytes).ok()?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

pub fn invite_link(token: &str) -> Option<String> {
    let id = bot_id_of(token)?;
    Some(format!(
        "https://discord.com/oauth2/authorize?client_id={id}&permissions=3145728&integration_type=0&scope=bot+applications.commands"
    ))
}

/// The bot token in `discord-bot.token`, readable by the owner only.
#[derive(Debug)]
pub struct TokenStore(PathBuf);

impl TokenStore {
    pub fn open(file: PathBuf) -> Self {
        TokenStore(file)
    }
    pub fn read(&self) -> Option<String> {
        let t = clean_token(&std::fs::read_to_string(&self.0).ok()?);
        (!t.is_empty()).then_some(t)
    }
    pub fn write(&self, raw: &str) -> std::io::Result<()> {
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = self.0.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        opts.open(&tmp)?.write_all(clean_token(raw).as_bytes())?;
        std::fs::rename(&tmp, &self.0)
    }
    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
