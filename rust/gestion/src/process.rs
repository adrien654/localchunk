use crate::cage::{self, Cage};
use crate::system;
use crate::text::Result;
use crate::{bail, tr};
use regex::Regex;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};

static JOIN_LEAVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\[[^\]]*\] ?)+: (?:System chat: )?([A-Za-z0-9_]{3,16}) (joined|left) the game\s*$").unwrap());
static DONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]: Done \([0-9.,]+s\)!").unwrap());
static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());
pub static WORLD_SAVED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\[[^\]]*\] ?)+: (?:System chat: )?(?:Saved the (?:game|world)|Sauvegarde terminée)[ .!]*$").unwrap());

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stream {
    Out,
    Err,
    App,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Starting,
    Running,
    Stopping,
    Exited,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Exit {
    pub code: Option<i32>,
    pub requested: bool,
}

pub enum Event {
    Line(String, Stream),
    Ready,
    Joined(String),
    Left(String),
    Exit(Exit),
}

struct Shared {
    state: State,
    players: BTreeSet<String>,
    requested: bool,
    waits: Vec<(&'static Regex, oneshot::Sender<()>)>,
}

pub struct Proc {
    pub pid: Option<u32>,
    shared: Arc<Mutex<Shared>>,
    input: mpsc::UnboundedSender<String>,
    kill: mpsc::UnboundedSender<()>,
    exit: watch::Receiver<Option<Exit>>,
    #[cfg(windows)]
    door: Option<cage::Door>,
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn clean_command(input: &str) -> Result<String> {
    let c = input.trim();
    let c = c.strip_prefix('/').unwrap_or(c);
    if c.is_empty() {
        bail!("La commande est vide."; "Tape une commande Minecraft, par exemple « list ».");
    }
    if c.chars().count() > 1000 {
        bail!("Commande trop longue."; "Raccourcis la commande (1000 caractères maximum).");
    }
    if c.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        bail!("La commande contient un caractère interdit (retour à la ligne ou caractère de contrôle)."; "Envoie une seule commande à la fois, sur une seule ligne.");
    }
    Ok(c.into())
}

fn environment() -> Vec<(String, String)> {
    const KEEP: &[&str] = &[
        "SystemRoot", "windir", "TEMP", "TMP", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOMEDRIVE", "HOMEPATH", "COMPUTERNAME", "USERNAME", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS", "PATHEXT",
        "ComSpec", "HOME", "LANG", "LC_ALL", "USER", "LOGNAME", "TMPDIR", "TZ",
    ];
    let mut v: Vec<_> = KEEP.iter().filter_map(|k| Some(((*k).to_owned(), std::env::var(k).ok()?))).collect();
    v.push(("PATH".into(), if cfg!(windows) { system::system32().to_string_lossy().into_owned() } else { "/usr/local/bin:/usr/bin:/bin".into() }));
    v
}

impl Proc {
    pub fn start(java: &Path, args: &[String], cwd: &Path, cage: Option<&Cage>) -> std::io::Result<(Arc<Self>, mpsc::UnboundedReceiver<Event>)> {
        let args: Vec<String> = cage.iter().filter(|_| !cfg!(windows)).flat_map(|c| c.jvm(&c.dir)).chain(args.iter().cloned()).collect();
        Self::start_raw(java, &args, cwd, cage)
    }

    #[doc(hidden)]
    pub fn start_raw(java: &Path, args: &[String], cwd: &Path, cage: Option<&Cage>) -> std::io::Result<(Arc<Self>, mpsc::UnboundedReceiver<Event>)> {
        #[cfg(windows)]
        if let Some(c) = cage {
            let mut child = cage::spawn(c, java, args)?;
            let (wait, kill) = (tokio::task::spawn_blocking(child.waiter()), child.killer());
            let file = |f: Option<std::fs::File>| tokio::fs::File::from_std(f.expect("stdio"));
            let (i, o, e) = (file(child.stdin.take()), file(child.stdout.take()), file(child.stderr.take()));
            let (mut p, rx) = Self::follow(Some(child.pid), i, o, e, async move { wait.await.ok().flatten() }, move || kill());
            p.door = child.door.take();
            return Ok((Arc::new(p), rx));
        }
        let mut command = system::command(java);
        command.args(args).current_dir(cwd).env_clear().envs(environment()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(target_os = "linux")]
        if let Some(c) = cage { cage::confine(c, &mut command)?; }
        let mut child = command.spawn()?;
        let (i, o, e) = (child.stdin.take().expect("entrée redirigée"), child.stdout.take().expect("sortie redirigée"), child.stderr.take().expect("sortie redirigée"));
        let (kill, mut killed) = mpsc::unbounded_channel::<()>();
        let pid = child.id();
        let wait = async move {
            loop {
                tokio::select! {
                    s = child.wait() => return s.ok().and_then(|s| s.code()),
                    Some(()) = killed.recv() => { let _ = child.start_kill(); }
                }
            }
        };
        let (p, rx) = Self::follow(pid, i, o, e, wait, move || { let _ = kill.send(()); });
        Ok((Arc::new(p), rx))
    }

    fn follow(
        pid: Option<u32>, mut stdin: impl AsyncWrite + Unpin + Send + 'static, stdout: impl AsyncRead + Unpin + Send + 'static, stderr: impl AsyncRead + Unpin + Send + 'static, wait: impl Future<Output = Option<i32>> + Send + 'static, end: impl Fn() + Send + 'static,
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (events, rx) = mpsc::unbounded_channel();
        let (input, mut lines) = mpsc::unbounded_channel::<String>();
        let (kill, mut killed) = mpsc::unbounded_channel();
        let (exit_tx, exit) = watch::channel(None);
        let shared = Arc::new(Mutex::new(Shared { state: State::Starting, players: BTreeSet::new(), requested: false, waits: vec![] }));
        tokio::spawn(async move {
            while let Some(l) = lines.recv().await {
                if stdin.write_all(format!("{l}\n").as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let out = tokio::spawn(read(stdout, Stream::Out, shared.clone(), events.clone()));
        let err = tokio::spawn(read(stderr, Stream::Err, shared.clone(), events.clone()));
        let sh = shared.clone();
        tokio::spawn(async move {
            tokio::pin!(wait);
            let code = loop {
                tokio::select! {
                    c = &mut wait => break c,
                    Some(()) = killed.recv() => end(),
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(3), async { let _ = tokio::join!(out, err); }).await;
            let e = {
                let mut s = lock(&sh);
                s.state = State::Exited;
                s.players.clear();
                s.waits.clear();
                Exit { code, requested: s.requested }
            };
            let _ = events.send(Event::Exit(e));
            exit_tx.send_replace(Some(e));
        });
        (Self { pid, shared, input, kill, exit, #[cfg(windows)] door: None }, rx)
    }

    pub(crate) fn reach(&self, port: u16) -> std::io::Result<std::net::TcpStream> {
        #[cfg(windows)]
        if let Some(d) = &self.door { return d.reach(port); }
        std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
    }

    pub fn state(&self) -> State {
        lock(&self.shared).state
    }

    pub fn alive(&self) -> bool {
        self.state() != State::Exited
    }

    pub fn players(&self) -> Vec<String> {
        lock(&self.shared).players.iter().cloned().collect()
    }

    pub fn send(&self, command: &str) -> Result<()> {
        let c = clean_command(command)?;
        if !self.alive() || self.input.send(c).is_err() {
            bail!("Le serveur est éteint."; "Démarre le serveur pour envoyer des commandes.");
        }
        Ok(())
    }

    pub fn wait_line(&self, re: &'static Regex, limit: Duration) -> impl Future<Output = bool> + use<> {
        let (tx, rx) = oneshot::channel();
        let mut s = lock(&self.shared);
        if s.state != State::Exited {
            s.waits.push((re, tx));
        }
        drop(s);
        async move { matches!(tokio::time::timeout(limit, rx).await, Ok(Ok(()))) }
    }

    pub async fn wait_exit(&self) -> Exit {
        let mut r = self.exit.clone();
        match r.wait_for(Option::is_some).await {
            Ok(e) => e.expect("sortie connue"),
            Err(_) => Exit { code: None, requested: true },
        }
    }

    pub async fn stop(&self, limit: Duration, forced: impl FnOnce(String)) -> Exit {
        {
            let mut s = lock(&self.shared);
            if s.state != State::Exited {
                s.requested = true;
                s.state = State::Stopping;
            }
        }
        let _ = self.input.send("stop".into());
        match tokio::time::timeout(limit, self.wait_exit()).await {
            Ok(e) => e,
            Err(_) => {
                forced(tr!("Le serveur ne répond pas à la commande stop : arrêt forcé (le monde peut ne pas être entièrement sauvegardé)."));
                let _ = self.kill.send(());
                self.wait_exit().await
            }
        }
    }
}

async fn read(mut r: impl AsyncRead + Unpin, stream: Stream, shared: Arc<Mutex<Shared>>, tx: mpsc::UnboundedSender<Event>) {
    const MAX_LINE: usize = 64 * 1024;
    let mut buf: Vec<u8> = vec![];
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
        let n = r.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            if !buf.is_empty() {
                line(&buf, stream, &shared, &tx);
            }
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        let mut start = 0;
        while let Some(i) = buf[start..].iter().position(|b| *b == b'\n') {
            line(&buf[start..start + i], stream, &shared, &tx);
            start += i + 1;
        }
        buf.drain(..start);
        if buf.len() > MAX_LINE {
            line(&buf, stream, &shared, &tx);
            buf.clear();
        }
    }
}

pub fn clean_line(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    ANSI.replace_all(&s, "").chars().filter(|c| *c == '\t' || !c.is_control()).collect()
}

fn line(raw: &[u8], stream: Stream, shared: &Mutex<Shared>, tx: &mpsc::UnboundedSender<Event>) {
    let text = clean_line(raw);
    let mut after = vec![];
    {
        let mut s = lock(shared);
        if s.state == State::Starting && DONE.is_match(&text) {
            s.state = State::Running;
            after.push(Event::Ready);
        }
        if let Some(c) = JOIN_LEAVE.captures(&text) {
            let who = c[1].to_owned();
            if &c[2] == "joined" {
                s.players.insert(who.clone());
                after.push(Event::Joined(who));
            } else {
                s.players.remove(&who);
                after.push(Event::Left(who));
            }
        }
        let mut i = 0;
        while i < s.waits.len() {
            if s.waits[i].0.is_match(&text) { let _ = s.waits.swap_remove(i).1.send(()); } else { i += 1; }
        }
    }
    let _ = tx.send(Event::Line(text, stream));
    for e in after {
        let _ = tx.send(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn join(l: &str) -> Option<(String, String)> {
        JOIN_LEAVE.captures(l).map(|c| (c[1].into(), c[2].into()))
    }

    #[test]
    fn lignes_du_journal_seulement() {
        assert_eq!(join("[12:00:01 INFO]: Sam joined the game"), Some(("Sam".into(), "joined".into())));
        assert_eq!(join("[12:00:01] [Server thread/INFO] [minecraft/MinecraftServer]: System chat: Bob_1 left the game"), Some(("Bob_1".into(), "left".into())));
        for fake in ["[12:00:01 INFO]: <Sam> ]: Bob joined the game", "[12:00:01 INFO]: <Sam> Bob joined the game", "Bob joined the game", "[a]: [Not Secure] <x> [b]: Bob joined the game", "[x]: Bob joined the game !"] {
            assert_eq!(join(fake), None, "{fake}");
        }
        assert!(WORLD_SAVED.is_match("[12:00:01 INFO]: Saved the game") && WORLD_SAVED.is_match("[a] [b]: Saved the world"));
        assert!(!WORLD_SAVED.is_match("[12:00:01 INFO]: <Sam> Saved the game") && !WORLD_SAVED.is_match("[12:00:01 INFO]: * Sam Saved the game"));
    }

    #[test]
    fn commandes_et_lignes_nettoyees() {
        assert_eq!(clean_command(" /say é ").unwrap(), "say é");
        for bad in ["", " / ", "say a\nop Bob", "say a\rb", "x\u{2028}y", &"a".repeat(1001)] {
            assert!(clean_command(bad).is_err(), "{bad:.20?}");
        }
        assert_eq!(clean_line(b"\x1b[31mrouge\x1b[0m\x07\tok\r"), "rouge\tok");
        assert!(clean_line(&[0xff, 0xfe, b'a']).ends_with('a'));
    }
}
