use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::path::PathBuf;

use super::Activity;

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

pub struct Ipc {
    pipe: Box<dyn Pipe>,
    nonce: u64,
}

fn err(msg: &str) -> io::Error {
    io::Error::other(msg.to_string())
}

/// In a shared /tmp another user could pose as Discord, so only our own sockets count.
pub fn owner_ok(file_uid: u32, my_uid: u32) -> bool {
    file_uid == my_uid
}

#[cfg(windows)]
fn open(dirs: Option<&[PathBuf]>) -> Option<Box<dyn Pipe>> {
    let _ = dirs;
    (0..=9).find_map(|i| {
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!(r"\\.\pipe\discord-ipc-{i}"))
            .ok()?;
        // shortcut: no read timeout on named pipes, a silent Discord would block until it closes
        Some(Box::new(f) as Box<dyn Pipe>)
    })
}

#[cfg(unix)]
fn open(dirs: Option<&[PathBuf]>) -> Option<Box<dyn Pipe>> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    let bases: Vec<PathBuf> = match dirs {
        Some(d) => d.to_vec(),
        None => {
            let b = std::env::var_os("XDG_RUNTIME_DIR")
                .or_else(|| std::env::var_os("TMPDIR"))
                .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
            vec![b.clone(), b.join("app/com.discordapp.Discord"), b.join("snap.discord")]
        }
    };
    // SAFETY: getuid has no preconditions.
    let me = unsafe { libc::getuid() };
    for i in 0..=9 {
        for b in &bases {
            let p = b.join(format!("discord-ipc-{i}"));
            let Ok(m) = std::fs::metadata(&p) else { continue };
            if !owner_ok(m.uid(), me) {
                continue;
            }
            if let Ok(s) = UnixStream::connect(&p) {
                let t = Some(Duration::from_secs(5));
                let _ = s.set_read_timeout(t);
                let _ = s.set_write_timeout(t);
                return Some(Box::new(s));
            }
        }
    }
    None
}

impl Ipc {
    pub fn connect(app_id: &str, dirs: Option<&[PathBuf]>) -> Option<Ipc> {
        let mut ipc = Ipc {
            pipe: open(dirs)?,
            nonce: 0,
        };
        ipc.send(0, &json!({ "v": 1, "client_id": app_id })).ok()?;
        Some(ipc)
    }

    pub fn show(&mut self, a: Option<&Activity>) -> io::Result<()> {
        self.nonce += 1;
        let mut args = json!({ "pid": std::process::id() });
        if let Some(a) = a {
            args["activity"] = a.to_json();
        }
        let msg = json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": self.nonce.to_string() });
        self.send(1, &msg)
    }

    /// One frame out, one frame back.
    fn send(&mut self, op: u32, body: &Value) -> io::Result<()> {
        let data = serde_json::to_vec(body)?;
        let mut frame = Vec::with_capacity(8 + data.len());
        frame.extend(op.to_le_bytes());
        frame.extend((data.len() as u32).to_le_bytes());
        frame.extend(data);
        self.pipe.write_all(&frame)?;
        self.pipe.flush()?;
        let mut head = [0u8; 8];
        self.pipe.read_exact(&mut head)?;
        let answer_op = u32::from_le_bytes(head[..4].try_into().unwrap());
        let len = u32::from_le_bytes(head[4..].try_into().unwrap());
        if len > 64_000 {
            return Err(err("Discord answer too long"));
        }
        let mut buf = vec![0u8; len as usize];
        self.pipe.read_exact(&mut buf)?;
        if answer_op == 2 {
            return Err(err("Discord closed the connection"));
        }
        Ok(())
    }
}
