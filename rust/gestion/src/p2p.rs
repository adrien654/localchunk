//! Partage par code : un hôte P2P par serveur, actif seulement quand le serveur est prêt et réglé en mode P2P.
//! L'identité et le code sont chiffrés par le système ; ceux des versions 1.x sont repris, donc le code ne change pas.
use crate::fs_safe::{read_json, write_atomic, write_json};
use crate::manager::Manager;
use crate::text::{Error, Result};
use crate::{bail, tr};
use lc_coeur::code::{Code, Invite, hex, parse_hex32, short_key};
use lc_coeur::host::{Host, HostOptions, Key, Warning};
use lc_coeur::net::Net;
use lc_coeur::secret;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
struct Identity {
    seed: String,
    code: String,
}

/// Appareils et choix d'un serveur. Les identités d'invités ont changé avec le nouveau réseau : ces listes sont
/// donc propres à la version 2.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct Guests {
    known: Vec<String>,
    banned: Vec<String>,
    closed: bool,
}

enum Slot {
    Starting,
    Failed(Instant),
    On(Arc<Host>),
}

pub struct Peer {
    pub key: Key,
    pub short: String,
    pub name: Option<String>,
    pub playing: bool,
}

pub struct Share {
    pub code: String,
    pub link: String,
    pub online: bool,
    pub starting: bool,
    pub accepting: bool,
    pub peers: Vec<Peer>,
    pub banned: Vec<(Key, String)>,
    pub warnings: Vec<String>,
}

struct Inner {
    data: PathBuf,
    net: Net,
    slots: Mutex<HashMap<String, Slot>>,
    changed: watch::Sender<u64>,
}

#[derive(Clone)]
pub struct P2p(Arc<Inner>);

impl P2p {
    /// `data` : dossier de données de l'application.
    pub fn new(data: PathBuf, net: Net) -> Self {
        Self(Arc::new(Inner { data, net, slots: Mutex::default(), changed: watch::Sender::new(0) }))
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }
    fn touch(&self) {
        self.0.changed.send_modify(|n| *n = n.wrapping_add(1));
    }
    fn slots(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        self.0.slots.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn file(&self, id: &str, ext: &str) -> PathBuf {
        debug_assert!(id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
        self.0.data.join("p2p").join(format!("{id}.{ext}"))
    }

    fn identity(&self, id: &str) -> Result<(Zeroizing<Key>, Code)> {
        let new = std::fs::read(self.file(id, "id2")).ok().and_then(|b| secret::open(&b).ok());
        let raw = new.or_else(|| secret::open_v1_bytes(&self.0.data, &std::fs::read(self.file(id, "bin")).ok()?));
        let old = raw.and_then(|r| serde_json::from_slice::<Identity>(&r).ok()).and_then(|i| Some((Zeroizing::new(parse_hex32(&i.seed)?), Code::parse(&i.code)?)));
        match old {
            Some(v) if self.file(id, "id2").is_file() => Ok(v),
            Some(v) => { self.write(id, &v)?; Ok(v) }
            None => self.renew(id),
        }
    }

    fn write(&self, id: &str, (seed, code): &(Zeroizing<Key>, Code)) -> Result<()> {
        let raw = Zeroizing::new(serde_json::to_vec(&Identity { seed: hex(seed.as_ref()), code: code.as_str().into() })?);
        let Ok(sealed) = secret::seal(&raw) else { bail!("Le chiffrement du système n'est pas disponible."; "Redémarre ton PC puis réessaie.") };
        write_atomic(&self.file(id, "id2"), &sealed)
    }

    fn renew(&self, id: &str) -> Result<(Zeroizing<Key>, Code)> {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::fill(seed.as_mut()).map_err(Error::technical)?;
        let v = (seed, Code::generate());
        self.write(id, &v)?;
        Ok(v)
    }

    fn guests(&self, id: &str) -> Guests {
        read_json(&self.file(id, "invites2.json")).ok().flatten().unwrap_or_default()
    }
    fn save_guests(&self, id: &str, g: &Guests) -> Result<()> {
        write_json(&self.file(id, "invites2.json"), g)
    }

    /// Accorde les hôtes à l'état des serveurs. Appelé à chaque changement ; ne bloque jamais.
    pub fn sync(&self, m: &Manager) {
        let views = m.list();
        let ids: HashSet<&str> = views.iter().map(|v| v.cfg.id.as_str()).collect();
        let mut slots = self.slots();
        let gone: Vec<String> = slots.keys().filter(|id| !ids.contains(id.as_str()) || !m.wants_p2p(id)).cloned().collect();
        for id in gone {
            if let Some(Slot::On(h)) = slots.remove(&id) { tokio::spawn(async move { h.stop().await }); }
        }
        for v in views.iter().filter(|v| m.wants_p2p(&v.cfg.id)) {
            // Échec précédent (pas de réseau) : nouvel essai toutes les 30 secondes.
            let retry = match slots.get(&v.cfg.id) { None => true, Some(Slot::Failed(t)) => t.elapsed() > Duration::from_secs(30), _ => false };
            if retry {
                slots.insert(v.cfg.id.clone(), Slot::Starting);
                tokio::spawn(self.clone().start(m.clone(), v.cfg.id.clone(), v.cfg.port, v.cfg.name.clone()));
            }
        }
    }

    async fn start(self, m: Manager, id: String, port: u16, name: String) {
        self.touch();
        let g = self.guests(&id);
        let keys = |l: &[String]| l.iter().filter_map(|k| parse_hex32(k)).collect::<Vec<_>>();
        let made = match self.identity(&id) {
            Ok((seed, code)) => Host::start(self.0.net.clone(), HostOptions { seed: *seed, code, mc_port: port, server_name: name, banned: keys(&g.banned).into_iter().collect(), known: keys(&g.known), accepting: !g.closed }).await.ok(),
            Err(_) => None,
        };
        let Some(h) = made.map(Arc::new) else {
            if let Some(s) = self.slots().get_mut(&id) { *s = Slot::Failed(Instant::now()); }
            return self.touch();
        };
        // Arrêté ou changé de mode pendant le démarrage.
        let keep = { let mut s = self.slots(); let k = matches!(s.get(&id), Some(Slot::Starting)) && m.wants_p2p(&id); if k { s.insert(id.clone(), Slot::On(h.clone())); } k };
        self.touch();
        if !keep { return h.stop().await; }
        let mut c = h.subscribe();
        while c.changed().await.is_ok() {
            // Appareils déjà venus : gardés d'un démarrage à l'autre.
            let known: Vec<String> = h.known().iter().map(|k| hex(k)).collect();
            let mut g = self.guests(&id);
            if !h.stopped() && g.known != known { g.known = known; let _ = self.save_guests(&id, &g); }
            self.touch();
            if h.stopped() { return; }
        }
    }

    fn host(&self, id: &str) -> Option<Arc<Host>> {
        match self.slots().get(id) { Some(Slot::On(h)) => Some(h.clone()), _ => None }
    }

    pub fn share(&self, id: &str, name: &str) -> Result<Share> {
        let (seed, code) = self.identity(id)?;
        let (h, g) = (self.host(id), self.guests(id));
        let starting = matches!(self.slots().get(id), Some(Slot::Starting));
        let failed = matches!(self.slots().get(id), Some(Slot::Failed(_)));
        let text = |w: Warning| match w {
            Warning::WrongCodes => tr!("Beaucoup de tentatives avec un mauvais code : les appareils inconnus sont refusés pendant 1 minute, ceux déjà venus passent toujours. Si ça se répète, crée un nouveau code."),
            Warning::Impostor => tr!("Quelqu'un d'autre utilise ton code pour se faire passer pour ton serveur. Crée un nouveau code et envoie-le seulement aux bonnes personnes."),
            Warning::Directory => tr!("Connexion au réseau P2P impossible. Vérifie ta connexion Internet : LocalChunk réessaie tout seul."),
        };
        let mut warnings: Vec<String> = h.iter().flat_map(|h| h.warnings()).map(text).collect();
        if failed { warnings.push(text(Warning::Directory)); }
        Ok(Share {
            link: Invite { host: Some(lc_coeur::code::public_key(&seed)), code: code.clone(), name: lc_coeur::code::clean_name(name) }.link(), code: code.as_str().into(), online: h.is_some(), starting, accepting: !g.closed,
            peers: h.iter().flat_map(|h| h.peers()).map(|p| Peer { short: short_key(&p.key), key: p.key, name: p.name, playing: p.streams > 0 }).collect(),
            banned: g.banned.iter().filter_map(|k| parse_hex32(k)).map(|k| (k, short_key(&k))).collect(), warnings,
        })
    }

    /// Nouveau code ET nouvelle identité : l'ancien code et l'ancien lien ne mènent plus nulle part.
    pub async fn regenerate(&self, m: &Manager, id: &str) -> Result<()> {
        self.renew(id)?;
        let mut g = self.guests(id);
        g.known.clear();
        self.save_guests(id, &g)?;
        let old = self.slots().remove(id);
        if let Some(Slot::On(h)) = old { h.stop().await; }
        self.sync(m);
        self.touch();
        Ok(())
    }

    pub fn kick(&self, id: &str, k: &Key) {
        if let Some(h) = self.host(id) { h.kick(k); }
    }

    pub fn ban(&self, id: &str, k: Key, on: bool) -> Result<()> {
        let mut g = self.guests(id);
        let x = hex(&k);
        g.banned.retain(|b| *b != x);
        g.known.retain(|b| *b != x);
        if on { g.banned.push(x); }
        self.save_guests(id, &g)?;
        if let Some(h) = self.host(id) { h.ban(k, on); }
        self.touch();
        Ok(())
    }

    pub fn set_accepting(&self, id: &str, on: bool) -> Result<()> {
        let mut g = self.guests(id);
        g.closed = !on;
        self.save_guests(id, &g)?;
        if let Some(h) = self.host(id) { h.set_accepting(on); }
        self.touch();
        Ok(())
    }

    /// Serveurs supprimés : leur identité et leur code disparaissent aussi.
    pub fn prune(&self, m: &Manager) {
        let ids: HashSet<String> = m.list().into_iter().map(|v| v.cfg.id).collect();
        for e in std::fs::read_dir(self.0.data.join("p2p")).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let id = n.split('.').next().unwrap_or("");
            if id.len() == 36 && !ids.contains(id) { let _ = std::fs::remove_file(e.path()); }
        }
    }

    pub async fn stop_all(&self) {
        let all: Vec<Slot> = self.slots().drain().map(|(_, s)| s).collect();
        futures_util::future::join_all(all.into_iter().filter_map(|s| if let Slot::On(h) = s { Some(async move { h.stop().await }) } else { None })).await;
    }
}
