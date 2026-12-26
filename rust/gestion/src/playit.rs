//! playit.gg : agent officiel, version figée et vérifiée. Tourne seulement si un serveur en mode playit est allumé.
//! Règle de sécurité : un tunnel ne peut viser que CE PC et le port d'un serveur en mode playit, sinon l'agent est tué.
use crate::download::{self, Algo, Hash, post};
use crate::fs_safe::{random_hex, remove_dir, sha256_file, write_atomic};
use crate::manager::Manager;
use crate::model::NetworkMode;
use crate::text::{Error, Result};
use crate::{bail, err, system, tr};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

const API: &str = "https://api.playit.gg";
pub const VERSION: &str = "2.1.1";
#[cfg(windows)]
const AGENT: (&str, &str, u64) = ("playitd-windows-x86_64-signed.exe", "7b39d362b045b929e93c52a389172bfc0f323c4e0578255854391a9478d0b636", 7_911_008);
#[cfg(not(windows))]
const AGENT: (&str, &str, u64) = ("", "", 0);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Off,
    Starting,
    Running,
    BadKey,
    Limit,
    Error,
    Blocked,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub linked: bool,
    pub phase: Phase,
    pub message: Option<String>,
    /// Adresse publique, port local, raison si le tunnel est désactivé.
    pub tunnels: Vec<(String, u16, Option<String>)>,
    pub notices: Vec<String>,
    /// Page à ouvrir pendant la liaison du compte.
    pub claim: Option<String>,
}

struct Inner {
    dir: PathBuf,
    data: PathBuf,
    m: Manager,
    view: watch::Sender<View>,
    key: Mutex<Option<Zeroizing<String>>>,
    raw: Mutex<Vec<(String, String)>>,
    linking: Mutex<Option<JoinHandle<()>>>,
    wake: Notify,
    kill: Notify,
}

#[derive(Clone)]
pub struct Playit(Arc<Inner>);

fn valid_key(s: &str) -> bool {
    (32..=512).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Port visé, si la destination est bien ce PC.
fn local_port(dest: &str) -> Option<u16> {
    let (h, p) = dest.rsplit_once(':')?;
    ["127.0.0.1", "localhost", "[::1]"].contains(&h.to_lowercase().as_str()).then(|| p.parse().ok().filter(|p| *p > 0))?
}

/// Tunnels qui ne mènent pas à un serveur en mode playit.
fn forbidden(tunnels: &[(String, String)], ports: &[u16]) -> Vec<String> {
    tunnels.iter().filter(|(_, d)| !local_port(d).is_some_and(|p| ports.contains(&p))).map(|(a, d)| format!("{a} → {d}")).collect()
}

impl Playit {
    pub fn new(m: Manager) -> Self {
        let data = m.0.paths.data.clone();
        let me = Self(Arc::new(Inner { dir: data.join("playit"), data, m, view: watch::Sender::new(View::default()), key: Mutex::new(None), raw: Mutex::default(), linking: Mutex::new(None), wake: Notify::new(), kill: Notify::new() }));
        // La clé ne doit jamais traîner en clair si l'application s'est arrêtée brutalement.
        let _ = remove_dir(&me.0.dir.join("run"));
        let read = |f: &str| std::fs::read(me.0.dir.join(f)).ok();
        let k = read("secret2.bin").and_then(|b| lc_coeur::secret::open(&b).ok()).or_else(|| lc_coeur::secret::open_v1_bytes(&me.0.data, &read("secret.bin")?));
        me.set_key(k.and_then(|k| String::from_utf8(k.to_vec()).ok()).filter(|k| valid_key(k)).map(Zeroizing::new));
        me
    }

    pub fn available() -> bool {
        AGENT.2 > 0
    }
    pub fn subscribe(&self) -> watch::Receiver<View> {
        self.0.view.subscribe()
    }
    fn set(&self, f: impl FnOnce(&mut View)) {
        self.0.view.send_modify(f);
    }
    fn key(&self) -> MutexGuard<'_, Option<Zeroizing<String>>> {
        self.0.key.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn set_key(&self, k: Option<Zeroizing<String>>) {
        let on = k.is_some();
        *self.key() = k;
        self.0.m.0.playit_linked.store(on, SeqCst);
        self.set(|v| v.linked = on);
    }

    // -----------------------------------------------------------------------
    // Liaison du compte (parcours officiel de playit.gg)
    // -----------------------------------------------------------------------
    /// Page à ouvrir dans le navigateur.
    pub fn link(&self) -> String {
        let mut l = self.0.linking.lock().unwrap_or_else(|e| e.into_inner());
        if let (Some(h), Some(u)) = (&*l, &self.0.view.borrow().claim)
            && !h.is_finished()
        {
            return u.clone();
        }
        let code = random_hex(5);
        let url = format!("https://playit.gg/claim/{code}");
        self.set(|v| (v.claim, v.message) = (Some(url.clone()), Some(tr!("En attente de ta validation sur playit.gg…"))));
        let me = self.clone();
        *l = Some(tokio::spawn(async move {
            let r = tokio::time::timeout(Duration::from_secs(15 * 60), me.claim(&code)).await.unwrap_or_else(|_| Err(err!("Le délai de liaison est dépassé (15 min)."; "Recommence la liaison.")));
            let msg = match r { Ok(()) => tr!("Compte playit lié."), Err(e) => e.message };
            me.set(|v| (v.claim, v.message) = (None, Some(msg)));
            me.0.wake.notify_one();
        }));
        url
    }

    async fn claim(&self, code: &str) -> Result<()> {
        let ask = |path: &'static str, body: Value| async move { post::<Value>(&format!("{API}/claim/{path}"), &body).await.unwrap_or_default() };
        loop {
            let r = ask("setup", json!({ "code": code, "agent_type": "assignable", "version": format!("LocalChunk playitd {VERSION}") })).await;
            match (r["status"].as_str(), r["data"].as_str()) {
                (Some("success"), Some("UserAccepted")) => break,
                (Some("success"), Some("UserRejected")) => bail!("Tu as refusé la liaison sur playit.gg."; "Recommence si c'était une erreur."),
                (Some("fail"), _) => bail!("playit.gg a refusé le code de liaison."; "Recommence la liaison."),
                _ => tokio::time::sleep(Duration::from_secs(2)).await,
            }
        }
        for _ in 0..60 {
            let r = ask("exchange", json!({ "code": code })).await;
            if let Some(k) = r["data"]["secret_key"].as_str().filter(|k| valid_key(k)) {
                let k = Zeroizing::new(k.to_owned());
                let Ok(b) = lc_coeur::secret::seal(k.as_bytes()) else { bail!("Le chiffrement du système n'est pas disponible."; "Redémarre ton PC puis réessaie.") };
                write_atomic(&self.0.dir.join("secret2.bin"), &b)?;
                self.set_key(Some(k));
                return Ok(());
            }
            if r["status"] == "fail" && r["data"] != "NotAccepted" { break; }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        bail!("playit.gg n'a pas fourni la clé de l'agent."; "Recommence la liaison.")
    }

    pub fn cancel_link(&self) {
        if let Some(h) = self.0.linking.lock().unwrap_or_else(|e| e.into_inner()).take() { h.abort(); }
        self.set(|v| (v.claim, v.message) = (None, None));
    }

    pub fn unlink(&self) {
        self.cancel_link();
        self.set_key(None);
        for f in ["secret.bin", "secret2.bin"] { let _ = std::fs::remove_file(self.0.dir.join(f)); }
        self.0.kill.notify_one();
        self.set(|v| *v = View { message: Some(tr!("Compte délié : la clé a été effacée de ce PC.")), ..View::default() });
    }

    /// Nouvel essai demandé par l'utilisateur après un blocage ou une erreur.
    pub fn retry(&self) {
        self.set(|v| (v.phase, v.message) = (Phase::Off, None));
        self.0.wake.notify_one();
    }

    // -----------------------------------------------------------------------
    // Agent
    // -----------------------------------------------------------------------
    fn ports(&self) -> Vec<u16> {
        self.0.m.list().iter().filter(|s| s.cfg.network == NetworkMode::Playit).map(|s| s.cfg.port).collect()
    }
    fn wanted(&self) -> bool {
        self.key().is_some() && !matches!(self.0.view.borrow().phase, Phase::Blocked | Phase::BadKey) && self.0.m.list().iter().any(|s| s.alive && s.cfg.network == NetworkMode::Playit)
    }

    /// Tourne pendant toute la vie de l'application.
    pub async fn run(self) {
        if !Self::available() { return; }
        let mut changed = self.0.m.subscribe();
        let mut crashes: Vec<Instant> = vec![];
        loop {
            while !self.wanted() {
                tokio::select! { _ = changed.changed() => {} () = self.0.wake.notified() => {} }
            }
            if let Err(e) = self.session().await {
                self.set(|v| (v.phase, v.message, v.tunnels) = (Phase::Error, Some(e.message), vec![]));
            }
            let _ = remove_dir(&self.0.dir.join("run"));
            self.0.raw.lock().unwrap_or_else(|e| e.into_inner()).clear();
            if !self.wanted() {
                self.set(|v| if !matches!(v.phase, Phase::Blocked | Phase::BadKey) { (v.phase, v.message) = (Phase::Off, None); v.tunnels.clear(); });
                continue;
            }
            // Arrêt inattendu : au plus cinq relances en dix minutes, de plus en plus espacées.
            crashes.retain(|t| t.elapsed() < Duration::from_secs(600));
            crashes.push(Instant::now());
            if crashes.len() > 5 {
                self.set(|v| (v.phase, v.message, v.tunnels) = (Phase::Error, Some(tr!("L'agent playit plante en boucle : il a été arrêté.")), vec![]));
                self.0.wake.notified().await;
                crashes.clear();
                continue;
            }
            let wait = [3u64, 10, 30, 60, 120][crashes.len() - 1];
            self.set(|v| (v.phase, v.message, v.tunnels) = (Phase::Starting, Some(tr!("L'agent playit s'est arrêté : nouvelle tentative dans {0} s.", wait)), vec![]));
            tokio::select! { () = tokio::time::sleep(Duration::from_secs(wait)) => {} () = self.0.wake.notified() => {} }
        }
    }

    async fn binary(&self) -> Result<PathBuf> {
        let exe = self.0.dir.join("bin").join(if cfg!(windows) { "playitd.exe" } else { "playitd" });
        if sha256_file(&exe).is_ok_and(|h| h == AGENT.1) { return Ok(exe); }
        let _ = std::fs::remove_file(&exe);
        let url = format!("https://github.com/playit-cloud/playit-agent/releases/download/v{VERSION}/{}", AGENT.0);
        let hash = Hash::new(Algo::Sha256, AGENT.1).ok_or_else(|| Error::technical("empreinte"))?;
        download::file(&url, &exe, &hash, Some(AGENT.2), &|r| self.set(|v| v.message = Some(tr!("Téléchargement de l'agent playit… {0}", r.map(|r| format!("{} %", (r * 100.0) as u32)).unwrap_or_default())))).await?;
        Ok(exe)
    }

    async fn session(&self) -> Result<()> {
        self.set(|v| (v.phase, v.message) = (Phase::Starting, None));
        let exe = self.binary().await?;
        let key_file = self.0.dir.join("run").join("agent.key");
        std::fs::create_dir_all(self.0.dir.join("run"))?;
        std::fs::create_dir_all(self.0.dir.join("logs"))?;
        // La clé n'est jamais un argument (visible dans la liste des processus) : elle passe par l'entrée standard.
        let mut child = system::command(&exe).args(["--ipc", "stdio", "--secret-path"]).arg(&key_file).arg("--log-path").arg(self.0.dir.join("logs/playitd.log")).current_dir(&self.0.dir)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
        let mut stdin = child.stdin.take().expect("entrée redirigée");
        let mut lines = BufReader::new(child.stdout.take().expect("sortie redirigée")).lines();
        let mut changed = self.0.m.subscribe();
        let mut sent = false;
        loop {
            tokio::select! {
                l = lines.next_line() => match l {
                    Ok(Some(l)) if l.len() < 4 << 20 => if let Ok(v) = serde_json::from_str::<Value>(&l)
                        && !self.message(&v, &mut stdin, &mut sent, &key_file).await { return self.end(child, stdin, true).await },
                    Ok(Some(_)) => {}
                    _ => { let _ = child.wait().await; return Ok(()); }
                },
                () = self.0.kill.notified() => return self.end(child, stdin, true).await,
                _ = changed.changed() => {
                    // Un serveur a changé de mode : l'agent n'en sait rien, et le tunnel resterait ouvert sur Internet.
                    if !self.tunnels_allowed() { return self.end(child, stdin, true).await; }
                    if !self.wanted() { return self.end(child, stdin, false).await; }
                }
            }
        }
    }

    async fn end(&self, mut child: Child, mut stdin: ChildStdin, now: bool) -> Result<()> {
        if !now {
            let _ = send(&mut stdin, json!({ "type": "stop" })).await;
            drop(stdin);
            if tokio::time::timeout(Duration::from_secs(5), child.wait()).await.is_ok() { return Ok(()); }
        }
        let _ = child.kill().await;
        Ok(())
    }

    fn tunnels_allowed(&self) -> bool {
        let bad = forbidden(&self.0.raw.lock().unwrap_or_else(|e| e.into_inner()), &self.ports());
        if bad.is_empty() { return true; }
        self.set(|v| {
            v.phase = Phase::Blocked;
            v.tunnels.clear();
            v.message = Some(tr!("Agent arrêté par sécurité : ce compte a des tunnels qui ne pointent pas vers un serveur Minecraft en mode playit de cette app ({0}). Supprime ou corrige ces tunnels sur playit.gg, ou utilise un compte playit dédié.", bad.join(", ")));
        });
        false
    }

    /// false : l'agent doit être arrêté tout de suite.
    async fn message(&self, v: &Value, stdin: &mut ChildStdin, sent: &mut bool, key_file: &std::path::Path) -> bool {
        let life = match v["message_kind"].as_str() {
            Some("hello") => { let _ = send(stdin, json!({ "type": "subscribe" })).await; return true; }
            Some("response") => &v["data"]["response"]["data"]["snapshot"]["lifecycle"],
            Some("event") if v["data"]["event"]["type"] == "lifecycle" => &v["data"]["event"]["data"],
            _ => return true,
        };
        let bad_key = || { self.set(|v| (v.phase, v.message, v.tunnels) = (Phase::BadKey, Some(tr!("playit.gg a refusé la clé de cet agent (agent supprimé ou délié du compte ?). Délie puis relie ton compte.")), vec![])); false };
        let text = |v: &Value| v.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect::<String>();
        match life["state"].as_str() {
            // Une clé refusée ramène l'agent ici : jamais renvoyée en boucle.
            Some("waiting_for_secret") if *sent => return bad_key(),
            Some("waiting_for_secret") => {
                let Some(k) = self.key().clone() else { return false };
                *sent = true;
                let _ = send(stdin, json!({ "type": "set_secret", "secret": *k })).await;
            }
            Some("has_invalid_secret") => return bad_key(),
            Some("disabled_over_limit") => self.set(|v| (v.phase, v.message, v.tunnels) = (Phase::Limit, Some(tr!("Ton compte playit a atteint la limite de son offre (agents ou ports).")), vec![])),
            Some("error") => { let m = tr!("Erreur de l'agent playit : {0}", text(&life["data"]["message"])); self.set(|v| (v.phase, v.message) = (Phase::Error, Some(m))) }
            Some("running") => {
                let _ = std::fs::remove_file(key_file); // déjà lue par l'agent
                let d = &life["data"];
                let list = || d["tunnels"].as_array().into_iter().flatten();
                *self.0.raw.lock().unwrap_or_else(|e| e.into_inner()) = list().map(|t| (text(&t["display_address"]), text(&t["destination"]))).collect();
                if !self.tunnels_allowed() { return false; }
                let tunnels = list().map(|t| (text(&t["display_address"]), local_port(&text(&t["destination"])).unwrap_or(0), (t["is_disabled"] == true).then(|| text(&t["disabled_reason"])))).collect();
                let say = |k: &str, f: &str| d[k].as_array().into_iter().flatten().map(|n| text(&n[f])).filter(|s| !s.is_empty()).take(10).collect::<Vec<_>>();
                let notices = [say("pending_tunnels", "status_msg"), say("notices", "message")].concat();
                self.set(|v| (v.phase, v.message, v.tunnels, v.notices) = (Phase::Running, None, tunnels, notices));
            }
            _ => {}
        }
        true
    }
}

async fn send(stdin: &mut ChildStdin, request: Value) -> std::io::Result<()> {
    static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let l = Zeroizing::new(format!("{}\n", json!({ "ipc_version": 3, "request_id": ID.fetch_add(1, SeqCst), "request": request })));
    stdin.write_all(l.as_bytes()).await?;
    stdin.flush().await
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnels_vers_ce_serveur_seulement() {
        let t = |d: &str| vec![("a.playit.gg".to_owned(), d.to_owned())];
        for ok in ["127.0.0.1:25565", "localhost:25565", "[::1]:25565"] { assert!(forbidden(&t(ok), &[25565]).is_empty(), "{ok}"); }
        for bad in ["127.0.0.1:22", "192.168.1.10:25565", "127.0.0.1.evil.com:25565", "0.0.0.0:25565", "localhost:0", "x", "", "127.0.0.1:25565:1"] { assert_eq!(forbidden(&t(bad), &[25565]).len(), 1, "{bad}"); }
        assert!(!valid_key("zz") && valid_key(&"a1".repeat(32)));
    }
}
