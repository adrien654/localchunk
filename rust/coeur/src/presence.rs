//! « Joue à LocalChunk » sur le profil Discord, par le Discord installé sur ce PC : aucun compte, aucun jeton, aucune
//! connexion réseau. Un profil est public : ni nom de serveur, ni code, ni adresse, ni joueurs.
use crate::fs_safe::{read_json, write_json};
use crate::text::Result;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

/// Identifiant public de l'application sur Discord (ce n'est pas un secret).
const CLIENT_ID: &str = "1584615605082918954";
const RETRY: Duration = Duration::from_secs(30);
const MAX_FRAME: usize = 64 << 10;

#[derive(Clone)]
pub struct Presence {
    file: PathBuf,
    on: watch::Sender<bool>,
}

impl Presence {
    pub fn new(data: PathBuf) -> Self {
        let file = data.join("discord-presence.json");
        let on = read_json::<Value>(&file).ok().flatten().is_none_or(|v| v["on"] != false);
        Self { file, on: watch::Sender::new(on) }
    }

    pub fn on(&self) -> bool {
        *self.on.borrow()
    }

    pub fn set(&self, on: bool) -> Result<()> {
        write_json(&self.file, &json!({ "on": on }))?;
        self.on.send_replace(on);
        Ok(())
    }

    pub async fn run(self) {
        let start = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let mut on = self.on.subscribe();
        loop {
            if on.wait_for(|v| *v).await.is_err() { return; }
            // Discord efface l'activité dès que le canal est fermé.
            tokio::select! {
                () = async { if let Some(s) = connect().await { let _ = show(s, start).await; } tokio::time::sleep(RETRY).await } => {}
                _ = on.wait_for(|v| !*v) => {}
            }
        }
    }
}

trait Pipe: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Pipe for T {}

/// Discord ouvre un canal numéroté de 0 à 9.
async fn connect() -> Option<Box<dyn Pipe>> {
    #[cfg(windows)]
    for i in 0..10 {
        if let Ok(p) = tokio::net::windows::named_pipe::ClientOptions::new().open(format!(r"\\.\pipe\discord-ipc-{i}")) { return Some(Box::new(p)); }
    }
    #[cfg(unix)]
    {
        let base = ["XDG_RUNTIME_DIR", "TMPDIR"].iter().find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty())).map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
        for d in ["", "app/com.discordapp.Discord", "snap.discord"] {
            for i in 0..10 {
                if let Ok(s) = tokio::net::UnixStream::connect(base.join(d).join(format!("discord-ipc-{i}"))).await { return Some(Box::new(s)); }
            }
        }
    }
    None
}

async fn send(s: &mut dyn Pipe, op: u32, v: &Value) -> std::io::Result<()> {
    let body = v.to_string().into_bytes();
    let mut f = op.to_le_bytes().to_vec();
    f.extend((body.len() as u32).to_le_bytes());
    f.extend(body);
    s.write_all(&f).await?;
    s.flush().await
}

async fn show(mut s: Box<dyn Pipe>, start: u64) -> std::io::Result<()> {
    send(&mut *s, 0, &json!({ "v": 1, "client_id": CLIENT_ID })).await?;
    loop {
        let (op, len) = (s.read_u32_le().await?, s.read_u32_le().await? as usize);
        if len > MAX_FRAME { return Err(std::io::ErrorKind::InvalidData.into()); }
        let mut buf = vec![0; len];
        s.read_exact(&mut buf).await?;
        let v: Value = serde_json::from_slice(&buf)?;
        match op {
            2 => return Ok(()),
            3 => send(&mut *s, 4, &v).await?,
            _ if v["evt"] == "READY" => {
                let activity = json!({ "timestamps": { "start": start }, "assets": { "large_image": "https://localchunk.com/assets/icon.png", "large_text": "LocalChunk" }, "buttons": [{ "label": "localchunk.com", "url": "https://localchunk.com" }] });
                send(&mut *s, 1, &json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": activity }, "nonce": start.to_string() })).await?;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(s: &mut (impl AsyncRead + Unpin)) -> (u32, Value) {
        let (op, len) = (s.read_u32_le().await.unwrap(), s.read_u32_le().await.unwrap());
        let mut b = vec![0; len as usize];
        s.read_exact(&mut b).await.unwrap();
        (op, serde_json::from_slice(&b).unwrap())
    }

    #[tokio::test]
    async fn dialogue() {
        let (a, mut b) = tokio::io::duplex(4096);
        let t = tokio::spawn(show(Box::new(a), 42));
        assert_eq!(read(&mut b).await, (0, json!({ "v": 1, "client_id": CLIENT_ID })));
        send(&mut b, 1, &json!({ "evt": "READY" })).await.unwrap();
        let (op, v) = read(&mut b).await;
        assert_eq!((op, &v["cmd"], &v["args"]["activity"]["timestamps"]["start"]), (1, &json!("SET_ACTIVITY"), &json!(42)));
        send(&mut b, 3, &json!({ "x": 1 })).await.unwrap();
        assert_eq!(read(&mut b).await, (4, json!({ "x": 1 })));
        send(&mut b, 2, &json!({})).await.unwrap();
        assert!(t.await.unwrap().is_ok());
    }
}
