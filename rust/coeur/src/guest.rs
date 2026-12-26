//! Invité P2P : se connecte à UN hôte, ouvre 127.0.0.1:<port> pour Minecraft, et relie chaque connexion
//! Minecraft à l'hôte par un flux chiffré.
//!
//! Réactivité : `prepare` fait d'avance tout ce qui est lent (étirement du code, annuaire, prise réseau) dès
//! que le code est complet, sans rien envoyer à l'hôte. « Rejoindre » n'a plus que la connexion à faire.
use crate::UserError;
use crate::code::{Invite, Keys, Role, clean_name, guest_seed, hex, proof, proof_ok};
use crate::gate::{Check, varint};
use crate::host::{Key, join};
use crate::net::{Found, Net, channel};
use crate::wire::{self, ALPN, Deny, Hello, Reply, close};
use futures_util::StreamExt;
use iroh::endpoint::{Connection, ConnectionError};
use iroh::{Endpoint, EndpointAddr};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, OnceCell, Semaphore, watch};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Hôte probablement éteint, ou simple nouvel essai : on n'insiste pas sur une adresse muette.
const SHORT_TIMEOUT: Duration = Duration::from_secs(4);
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);
const PREPARED_FOR: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_LOCAL: usize = 8;
const MAX_STATUS: usize = 1 << 20;
/// Reconnexion automatique : vite d'abord, puis toutes les 5 s, et toutes les 30 s après quelques minutes.
fn retry_delay(tries: u32) -> Duration {
    Duration::from_millis(match tries {
        0 => 300,
        1 => 1_000,
        2 => 2_000,
        3..60 => 5_000,
        _ => 30_000,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Searching,
    Connecting,
    Connected,
}

/// Dernier test du serveur Minecraft de l'hôte, à travers le tunnel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Minecraft {
    #[default]
    Testing,
    Up { version: Option<String>, online: Option<u64>, max: Option<u64> },
    Down(&'static str),
    /// L'hôte lui-même ne répond plus (et pas seulement son serveur Minecraft).
    HostLost(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct View {
    pub phase: Phase,
    pub host: Option<Key>,
    pub server_name: Option<String>,
    pub port: Option<u16>,
    pub connections: usize,
    pub minecraft: Minecraft,
    /// Le trafic passe par un relais (toujours chiffré de bout en bout) au lieu d'aller en direct.
    pub relayed: bool,
}

#[derive(Clone)]
struct Ready {
    keys: Keys,
    ep: Endpoint,
    addr: EndpointAddr,
    patience: Duration,
}

struct Prepared {
    invite: Invite,
    at: Instant,
    cell: OnceCell<Result<Ready, UserError>>,
}

struct Session {
    ep: Endpoint,
    conn: watch::Receiver<Option<Connection>>,
    tasks: Vec<JoinHandle<()>>,
}

struct Shared {
    net: Net,
    seed: Zeroizing<Key>,
    view: watch::Sender<View>,
    prepared: Mutex<Option<Arc<Prepared>>>,
    session: Mutex<Option<Session>>,
    /// Demande de reconnexion immédiate (Minecraft se connecte, ou bouton « Tester »).
    wake: Notify,
}

#[derive(Clone)]
pub struct Guest(Arc<Shared>);

pub struct Joined {
    pub host: Key,
    pub server_name: Option<String>,
}

const NOT_FOUND: UserError = UserError::new("Aucun serveur trouvé avec ce code.", "Vérifie le code, et que le serveur de l'hôte est allumé en mode « LocalChunk P2P ».");
const UNREACHABLE: UserError = UserError::new(
    "Connexion impossible à l'hôte.",
    "Vérifie le code et que le serveur est allumé. Si vous êtes tous les deux sur une connexion mobile (4G/5G), la connexion directe peut être bloquée par l'opérateur.",
);
const SILENT: UserError = UserError::new("L'hôte ne répond pas.", "Vérifie que son serveur est allumé en mode « LocalChunk P2P ».");
const REFUSED: UserError = UserError::new("Connexion refusée par l'hôte.", "Le code a peut-être changé, ou tu as été retiré par l'hôte.");
const BAD_CODE: UserError = UserError::new("Code refusé par le serveur.", "Vérifie le code ou demande un nouveau lien à l'hôte.");
const BAD_VERSION: UserError = UserError::new("Version de LocalChunk incompatible.", "Mettez LocalChunk à jour des deux côtés.");
const FAKE_HOST: UserError = UserError::new("Ce serveur n'a pas prouvé qu'il connaît le code : connexion refusée.", "Ce n'est peut-être pas le bon serveur. Demande un lien à l'hôte.");
const NO_PORT: UserError = UserError::new("Aucun port local disponible.", "Ferme les autres programmes Minecraft puis réessaie.");
const HOST_SILENT: &str = "L'hôte ne répond pas.";

impl Guest {
    pub fn new(net: Net, seed: Zeroizing<Key>) -> Self {
        Self(Arc::new(Shared {
            net,
            seed,
            view: watch::Sender::new(View::default()),
            prepared: Mutex::new(None),
            session: Mutex::new(None),
            wake: Notify::new(),
        }))
    }

    pub fn subscribe(&self) -> watch::Receiver<View> {
        self.0.view.subscribe()
    }

    /// Prépare la connexion en arrière-plan. L'hôte n'est pas contacté tant que « Rejoindre » n'est pas cliqué.
    pub async fn prepare(&self, invite: Invite) {
        let p = self.0.prepared_for(invite);
        let _ = p.cell.get_or_init(|| self.0.make_ready(&p.invite)).await;
    }

    pub async fn join(&self, invite: Invite, name: Option<String>, preferred_port: u16) -> Result<Joined, UserError> {
        self.leave().await;
        let s = &self.0;
        s.set(|v| *v = View { phase: Phase::Searching, ..View::default() });
        // Annulée ou en échec : l'écran revient à l'accueil, quoi qu'il arrive.
        let mut undo = Undo(Some(s.clone()));
        let p = s.prepared_for(invite.clone());
        let warm = p.cell.initialized();
        let first = p.cell.get_or_init(|| s.make_ready(&p.invite)).await.clone();
        s.set(|v| v.phase = Phase::Connecting);
        let mut attempt = match &first {
            Ok(r) => open(r, name.as_deref()).await,
            Err(e) => Err(e.clone()),
        };
        let mut ready = first.ok();
        // Préparation un peu ancienne : l'hôte a pu changer de réseau entre-temps, un essai à neuf.
        if warm && matches!(attempt, Err(ref e) if [NOT_FOUND, UNREACHABLE, SILENT].contains(e)) {
            let fresh = s.make_ready(&invite).await?;
            attempt = open(&fresh, name.as_deref()).await;
            ready = Some(fresh);
        }
        *s.prepared.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let ready = ready.ok_or(UNREACHABLE);
        let (conn, server_name) = match attempt {
            Ok(v) => v,
            Err(e) => {
                if let Ok(r) = ready {
                    tokio::spawn(async move { r.ep.close().await });
                }
                return Err(e);
            }
        };
        let ready = ready?;
        let (listeners, port) = listen(preferred_port).await.ok_or(NO_PORT)?;
        let host = *conn.remote_id().as_bytes();
        let (tx, rx) = watch::channel(Some(conn));
        s.set(|v| {
            *v = View {
                phase: Phase::Connected,
                host: Some(host),
                server_name: server_name.clone(),
                port: Some(port),
                ..View::default()
            }
        });
        undo.0 = None;
        let mut tasks = vec![tokio::spawn(supervise(s.clone(), ready.clone(), name, tx))];
        let slots = Arc::new(Semaphore::new(MAX_LOCAL));
        for l in listeners {
            tasks.push(tokio::spawn(accept(s.clone(), l, rx.clone(), slots.clone())));
        }
        *s.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(Session { ep: ready.ep, conn: rx, tasks });
        let me = self.clone();
        tokio::spawn(async move { me.probe().await });
        Ok(Joined { host, server_name })
    }

    /// Coupe tout de suite et prévient l'hôte.
    pub async fn leave(&self) {
        if let Some(ep) = self.cut() {
            let _ = tokio::time::timeout(Duration::from_secs(2), ep.close()).await;
        }
    }

    /// Pareil, sans rien attendre : l'adieu à l'hôte part en arrière-plan.
    pub fn leave_now(&self) {
        if let Some(ep) = self.cut() {
            tokio::spawn(async move { ep.close().await });
        }
    }

    fn cut(&self) -> Option<Endpoint> {
        let old = self.0.session.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.0.set(|v| *v = View::default());
        let old = old?;
        for t in &old.tasks {
            t.abort();
        }
        if let Some(c) = &*old.conn.borrow() {
            c.close(close::LEAVE.into(), b"");
        }
        Some(old.ep)
    }

    /// Vérifie de bout en bout (pont local, tunnel, serveur) avec la requête « statut » officielle de Minecraft.
    pub async fn probe(&self) {
        let Some(port) = self.0.view.borrow().port else { return };
        self.0.set(|v| v.minecraft = Minecraft::Testing);
        let r = match tokio::time::timeout(PROBE_TIMEOUT, status(port)).await {
            Ok(Ok(m)) => m,
            Ok(Err(e)) => Minecraft::Down(e),
            Err(_) => Minecraft::Down("Le serveur Minecraft de l'hôte ne répond pas."),
        };
        let lost = self.0.session.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.conn.borrow().is_none());
        self.0.set(|v| {
            if v.port == Some(port) {
                v.minecraft = if lost && !matches!(r, Minecraft::Up { .. }) { Minecraft::HostLost(HOST_SILENT) } else { r };
            }
        });
    }
}

struct Undo(Option<Arc<Shared>>);
impl Drop for Undo {
    fn drop(&mut self) {
        if let Some(s) = &self.0 {
            s.set(|v| *v = View::default());
        }
    }
}

impl Shared {
    fn set(&self, f: impl FnOnce(&mut View)) {
        self.view.send_if_modified(|v| {
            let before = v.clone();
            f(v);
            *v != before
        });
    }

    fn prepared_for(&self, invite: Invite) -> Arc<Prepared> {
        let mut slot = self.prepared.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = &*slot
            && p.invite == invite
            && p.at.elapsed() < PREPARED_FOR
            && !matches!(p.cell.get(), Some(Err(_)))
        {
            return p.clone();
        }
        let new = Arc::new(Prepared { invite, at: Instant::now(), cell: OnceCell::new() });
        if let Some(old) = slot.replace(new.clone())
            && let Some(Ok(r)) = old.cell.get()
        {
            let ep = r.ep.clone();
            tokio::spawn(async move { ep.close().await });
        }
        new
    }

    async fn make_ready(&self, invite: &Invite) -> Result<Ready, UserError> {
        let code = invite.code.clone();
        let derive = tokio::task::spawn_blocking(move || code.derive());
        let keys = derive.await.map_err(|_| UNREACHABLE)?;
        let found = self.net.find(&keys).await;
        let mut patience = CONNECT_TIMEOUT;
        let addr = match (&invite.host, found) {
            // Identité connue (lien, serveur enregistré) : elle seule compte, la fiche du code ne donne que l'adresse.
            (Some(h), Ok(Found::At(a))) if a.id.as_bytes() == h => a,
            (Some(h), f) => {
                if f == Ok(Found::Offline) {
                    patience = SHORT_TIMEOUT;
                }
                self.net.locate(h).await.ok_or(UserError::new("Lien invalide.", "Demande un nouveau lien à l'hôte."))?
            }
            (None, Ok(Found::At(a))) => a,
            (None, Ok(_)) => return Err(NOT_FOUND),
            (None, Err(_)) => return Err(UserError::new("Connexion au réseau P2P impossible.", "Vérifie ta connexion Internet.")),
        };
        let ep = self.net.endpoint(&guest_seed(&self.seed, addr.id.as_bytes()), false).await.map_err(|_| UNREACHABLE)?;
        Ok(Ready { keys, ep, addr, patience })
    }
}

/// Connexion chiffrée vers l'identité attendue, puis preuve mutuelle du code.
async fn open(r: &Ready, name: Option<&str>) -> Result<(Connection, Option<String>), UserError> {
    let conn = match tokio::time::timeout(r.patience, r.ep.connect(r.addr.clone(), ALPN)).await {
        Ok(Ok(c)) => c,
        Ok(Err(_)) => return Err(UNREACHABLE),
        Err(_) => return Err(SILENT),
    };
    let refused = |_| if closed_code(&conn).is_some() { REFUSED } else { SILENT };
    let ch = channel(&conn).map_err(|_| UNREACHABLE)?;
    let (host, me) = (*conn.remote_id().as_bytes(), *r.ep.id().as_bytes());
    let (mut tx, mut rx) = conn.open_bi().await.map_err(|_| REFUSED)?;
    let mine = proof(&r.keys.auth, Role::Guest, &ch, &host, &me);
    let hello = Hello { v: wire::VERSION, proof: hex(&mine), name: name.map(str::to_owned) };
    wire::send(&mut tx, &hello).await.map_err(refused)?;
    let _ = tx.finish();
    let e = match wire::recv::<Reply>(&mut rx, HELLO_TIMEOUT).await.map_err(refused)? {
        Reply::Welcome { proof: p, name } if proof_ok(&proof(&r.keys.auth, Role::Host, &ch, &host, &me), &p) => return Ok((conn, clean_name(&name))),
        // L'hôte aussi doit prouver qu'il connaît le code.
        Reply::Welcome { .. } => FAKE_HOST,
        Reply::Deny { reason: Deny::Code } => BAD_CODE,
        Reply::Deny { reason: Deny::Version } => BAD_VERSION,
    };
    conn.close(close::LEAVE.into(), b"");
    Err(e)
}

fn closed_code(conn: &Connection) -> Option<u64> {
    match conn.close_reason()? {
        ConnectionError::ApplicationClosed(c) => Some(c.error_code.into_inner()),
        _ => None,
    }
}

/// Surveille la connexion et la rétablit toute seule. Expulsé ou refusé : attend une demande du joueur.
async fn supervise(s: Arc<Shared>, mut ready: Ready, name: Option<String>, link: watch::Sender<Option<Connection>>) {
    loop {
        let Some(conn) = link.borrow().clone() else { return };
        let mut paths = conn.paths_stream();
        loop {
            tokio::select! {
                _ = conn.closed() => break,
                p = paths.next() => match p {
                    Some(list) => {
                        let relayed = list.iter().find(|p| p.is_selected()).map(|p| p.is_relay());
                        if let Some(r) = relayed { s.set(|v| v.relayed = r); }
                    }
                    None => { conn.closed().await; break; }
                },
            }
        }
        let mut wait = matches!(closed_code(&conn), Some(c) if [close::KICKED, close::DENIED].map(u64::from).contains(&c));
        link.send_replace(None);
        s.set(|v| v.minecraft = Minecraft::HostLost(if wait { REFUSED.message } else { HOST_SILENT }));
        let mut tries = 0u32;
        let fresh = loop {
            if wait {
                s.wake.notified().await;
            } else {
                tokio::select! { () = tokio::time::sleep(retry_delay(tries)) => {} () = s.wake.notified() => {} }
            }
            tries = tries.saturating_add(1);
            // Toujours la MÊME identité d'hôte : seule son adresse est redemandée à l'annuaire.
            match s.net.find(&ready.keys).await {
                Ok(Found::At(a)) if a.id == ready.addr.id => ready.addr = a,
                // Toujours éteint : on redemandera, sans frapper à une adresse morte. Une fois sur quatre, on
                // vérifie quand même, au cas où la fiche aurait été retirée par quelqu'un d'autre.
                Ok(Found::Offline) if tries % 4 != 0 => continue,
                _ => ready.addr = s.net.locate(ready.addr.id.as_bytes()).await.unwrap_or(ready.addr),
            }
            ready.patience = SHORT_TIMEOUT;
            match open(&ready, name.as_deref()).await {
                Ok((c, _)) => break c,
                Err(e) => {
                    wait = [REFUSED, BAD_CODE, BAD_VERSION, FAKE_HOST].contains(&e);
                    s.set(|v| v.minecraft = Minecraft::HostLost(e.message));
                }
            }
        };
        link.send_replace(Some(fresh));
        let me = Guest(s.clone());
        tokio::spawn(async move { me.probe().await });
    }
}

/// Ouvre le port sur 127.0.0.1 ET ::1 (« localhost » peut donner l'un ou l'autre). Jamais sur le réseau.
async fn listen(preferred: u16) -> Option<(Vec<TcpListener>, u16)> {
    for p in std::iter::once(preferred).chain(25566..=25575).chain([0, 0, 0]) {
        let Ok(v4) = TcpListener::bind((Ipv4Addr::LOCALHOST, p)).await else { continue };
        let port = v4.local_addr().ok()?.port();
        match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
            Ok(v6) => return Some((vec![v4, v6], port)),
            // Port pris en IPv6 par un autre programme : Minecraft pourrait se connecter à lui, on change de port.
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse || e.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(_) => return Some((vec![v4], port)),
        }
    }
    None
}

async fn accept(s: Arc<Shared>, l: TcpListener, link: watch::Receiver<Option<Connection>>, slots: Arc<Semaphore>) {
    // Les ponts vivent dans cet ensemble : quitter le serveur les coupe tous.
    let mut bridges = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            r = l.accept() => match r {
                Ok((sock, _)) => {
                    if let Ok(slot) = slots.clone().try_acquire_owned() {
                        let (s, link) = (s.clone(), link.clone());
                        bridges.spawn(async move { bridge(&s, sock, link).await; drop(slot); });
                    }
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
            Some(_) = bridges.join_next() => {}
        }
    }
}

struct Count<'a>(&'a Shared);
impl<'a> Count<'a> {
    fn new(s: &'a Shared) -> Self {
        s.set(|v| v.connections += 1);
        Self(s)
    }
}
impl Drop for Count<'_> {
    fn drop(&mut self) {
        self.0.set(|v| v.connections = v.connections.saturating_sub(1));
    }
}

async fn bridge(s: &Shared, mut sock: TcpStream, mut link: watch::Receiver<Option<Connection>>) {
    let _ = sock.set_nodelay(true);
    let _count = Count::new(s);
    if link.borrow().is_none() {
        s.wake.notify_one();
    }
    let open = async {
        let conn = link.wait_for(Option::is_some).await.ok()?.clone()?;
        conn.open_bi().await.ok()
    };
    let Ok(Some((tx, rx))) = tokio::time::timeout(Duration::from_secs(10), open).await else { return };
    let (r, w) = sock.split();
    join(r, tx, rx, w, None).await;
}

fn packet(id: u8, body: &[u8]) -> Vec<u8> {
    // Paquets de test courts : la longueur tient toujours sur un octet.
    let mut p = vec![(body.len() + 1) as u8, id];
    p.extend(body);
    p
}

async fn status(port: u16) -> Result<Minecraft, &'static str> {
    const DOWN: &str = "Le serveur Minecraft de l'hôte ne répond pas (éteint, en démarrage, ou mauvais port).";
    let mut sock = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.map_err(|_| DOWN)?;
    let mut hello = vec![0xff, 0x05, 9];
    hello.extend(b"localhost");
    hello.extend(port.to_be_bytes());
    hello.push(1);
    let mut out = packet(0, &hello);
    out.extend(packet(0, &[]));
    sock.write_all(&out).await.map_err(|_| DOWN)?;
    let mut buf = Vec::with_capacity(4096);
    loop {
        if let Some(json) = parse_status(&buf)? {
            let v: serde_json::Value = serde_json::from_slice(json).map_err(|_| "Réponse illisible du serveur.")?;
            let name = v["version"]["name"].as_str().map(|s| s.chars().filter(|c| !c.is_control()).take(60).collect());
            return Ok(Minecraft::Up { version: name, online: v["players"]["online"].as_u64(), max: v["players"]["max"].as_u64() });
        }
        if buf.len() > MAX_STATUS {
            return Err("Réponse trop grande.");
        }
        if sock.read_buf(&mut buf).await.map_err(|_| DOWN)? == 0 {
            return Err("Le serveur Minecraft de l'hôte a fermé la connexion.");
        }
    }
}

/// Paquet « statut » : longueur, identifiant, longueur du texte, JSON. None = pas encore complet.
fn parse_status(b: &[u8]) -> Result<Option<&[u8]>, &'static str> {
    const ODD: &str = "Réponse inattendue du serveur.";
    let get = |at| match varint(b, at) {
        Ok(v) => Ok(Some(v)),
        Err(Check::More) => Ok(None),
        Err(_) => Err(ODD),
    };
    let Some((len, start)) = get(0)? else { return Ok(None) };
    if len as usize > MAX_STATUS {
        return Err("Réponse trop grande.");
    }
    if b.len() < start + len as usize {
        return Ok(None);
    }
    let end = start + len as usize;
    match get(start)? {
        Some((0, at)) => match get(at)? {
            Some((n, at)) if at + n as usize <= end => Ok(Some(&b[at..at + n as usize])),
            _ => Err(ODD),
        },
        _ => Err(ODD),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statut_minecraft_malveillant() {
        assert_eq!(parse_status(&[]), Ok(None));
        assert_eq!(parse_status(&[4, 0, 2, b'{', b'}']), Ok(Some(&b"{}"[..])));
        assert!(parse_status(&[3, 0, 200, 1]).is_err()); // texte plus long que le paquet
        assert!(parse_status(&[0xff; 6]).is_err());
        assert!(parse_status(&[0xff, 0xff, 0xff, 0x7f]).is_err()); // 256 Mo annoncés
        let mut b = [0u8; 24];
        for i in 0..100_000 {
            getrandom::fill(&mut b).unwrap();
            let _ = parse_status(&b[..i % 25]);
        }
    }

    #[tokio::test]
    async fn port_local_jamais_expose() {
        let (l, port) = listen(0).await.unwrap();
        assert!(l.iter().all(|x| x.local_addr().unwrap().ip().is_loopback()));
        // Port demandé déjà pris : un autre est choisi.
        let (_l2, other) = listen(port).await.unwrap();
        assert_ne!(port, other);
    }
}
