//! Hôte P2P d'UN serveur Minecraft. Chaque connexion prouve le code, puis ses flux sont reliés à
//! 127.0.0.1:<port>, et à rien d'autre.
use crate::code::{Code, Keys, Role, clean_name, hex, proof, proof_ok};
use crate::gate::{Bucket, Check, check_handshake};
use crate::net::{Found, Net, channel};
use crate::wire::{self, Deny, Hello, Reply, close};
use iroh::endpoint::{Connection, Incoming, IncomingAddr, RecvStream, SendStream};
use iroh::{Endpoint, Watcher};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub type Key = [u8; 32];

const MINUTE: Duration = Duration::from_secs(60);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Un inconnu envoie son code dès la connexion : inutile de lui garder une place longtemps.
const HELLO_KNOWN: Duration = Duration::from_secs(15);
const HELLO_STRANGER: Duration = Duration::from_secs(6);
/// Poignées de main en cours, au total et par adresse : une seule adresse ne peut pas prendre toutes les places.
const MAX_HANDSHAKES: usize = 64;
const MAX_HANDSHAKES_PER_SOURCE: usize = 4;
/// Connexions chiffrées pas encore authentifiées, comptées à part pour les appareils connus et les inconnus.
const MAX_PENDING: usize = 32;
const MAX_CONNS: usize = 64;
const MAX_CONNS_PER_PEER: usize = 2;
const MAX_STREAMS_PER_PEER: u32 = 8;
const MAX_OPENS_PER_MIN: usize = 60;
const MAX_FAILS_PER_MIN: usize = 20;
/// Mauvais codes, toutes identités confondues. Assez haut pour qu'un petit envoi ne bloque pas les nouveaux
/// amis ; à ce rythme, deviner un code de 40 bits prendrait des milliers d'années.
const MAX_FAILS_TOTAL_PER_MIN: usize = 600;
/// Envoi d'un invité vers le serveur : un joueur normal envoie quelques Ko/s.
const GUEST_RATE: u32 = 2 << 20;
const GUEST_BURST: u32 = 8 << 20;
pub const MAX_KNOWN: usize = 500;
const ANNOUNCE_EVERY: Duration = Duration::from_secs(4 * 60);

pub struct HostOptions {
    pub seed: Key,
    pub code: Code,
    /// Port Minecraft local (le serveur écoute sur 127.0.0.1).
    pub mc_port: u16,
    pub server_name: String,
    pub banned: HashSet<Key>,
    /// Appareils déjà venus avec le bon code.
    pub known: Vec<Key>,
    pub accepting: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Warning {
    /// Beaucoup de mauvais codes : inconnus refusés une minute.
    WrongCodes,
    /// L'annuaire mène ce code vers un AUTRE hôte : quelqu'un qui connaît le code se fait passer pour toi.
    Impostor,
    /// Annuaire injoignable : les nouveaux invités ne trouveront pas le serveur.
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub key: Key,
    pub name: Option<String>,
    pub streams: usize,
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
enum Source {
    Ip(IpAddr),
    Relay(Key),
    Other,
}

struct Peer {
    name: Option<String>,
    conns: Vec<Connection>,
    streams: usize,
    opens: VecDeque<Instant>,
    bucket: Arc<Mutex<Bucket>>,
}

#[derive(Default)]
struct State {
    closed: bool,
    accepting: bool,
    banned: HashSet<Key>,
    known: VecDeque<Key>,
    sources: HashMap<Source, usize>,
    handshakes: usize,
    /// Connexions d'inconnus en attente du code, de la plus ancienne à la plus récente.
    strangers: VecDeque<Connection>,
    pending: HashMap<Key, usize>,
    pending_known: usize,
    fails: HashMap<Key, VecDeque<Instant>>,
    all_fails: VecDeque<Instant>,
    paused_until: Option<Instant>,
    peers: HashMap<Key, Peer>,
    warnings: HashSet<Warning>,
}

struct Inner {
    net: Net,
    ep: Endpoint,
    keys: Keys,
    mc_port: u16,
    name: String,
    state: Mutex<State>,
    changed: watch::Sender<()>,
}

pub struct Host {
    inner: Arc<Inner>,
    tasks: Vec<JoinHandle<()>>,
}

fn recent(q: &mut VecDeque<Instant>, now: Instant) -> usize {
    while q.front().is_some_and(|t| now.saturating_duration_since(*t) >= MINUTE) {
        q.pop_front();
    }
    q.len()
}

impl State {
    fn refused(&mut self, k: &Key, now: Instant) -> bool {
        let known = self.known.contains(k);
        let failed = self.fails.get_mut(k).is_some_and(|q| recent(q, now) >= MAX_FAILS_PER_MIN);
        self.closed || self.banned.contains(k) || failed || (!known && (!self.accepting || self.paused_until.is_some_and(|t| now < t)))
    }

    /// `guess` : vrai essai de code. Une connexion muette ne compte pas dans le plafond général.
    fn failed(&mut self, k: Key, guess: bool, now: Instant) {
        if self.fails.len() >= 2000 {
            self.fails.retain(|_, q| recent(q, now) > 0);
            // Clés jetables en masse : on oublie tout plutôt que de grossir sans fin, le plafond général reste.
            if self.fails.len() >= 2000 {
                self.fails.clear();
            }
        }
        self.fails.entry(k).or_default().push_back(now);
        if guess {
            self.all_fails.push_back(now);
            if recent(&mut self.all_fails, now) >= MAX_FAILS_TOTAL_PER_MIN {
                self.all_fails.clear();
                self.paused_until = Some(now + MINUTE);
                self.warnings.insert(Warning::WrongCodes);
            }
        }
    }

    fn remember(&mut self, k: Key) {
        if !self.known.contains(&k) {
            if self.known.len() >= MAX_KNOWN {
                self.known.pop_front();
            }
            self.known.push_back(k);
        }
    }
}

/// Place rendue automatiquement, même si la tâche est interrompue.
struct Slot<F: FnMut(&mut State)>(Arc<Inner>, F);
impl<F: FnMut(&mut State)> Drop for Slot<F> {
    fn drop(&mut self) {
        (self.1)(&mut self.0.lock());
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Une panique ailleurs ne doit pas rendre l'hôte muet : l'état reste cohérent entre deux opérations.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self) {
        self.changed.send_replace(());
    }

    fn warn(&self, w: Warning, on: bool) {
        let mut st = self.lock();
        let moved = if on { st.warnings.insert(w) } else { st.warnings.remove(&w) };
        drop(st);
        if moved {
            self.notify();
        }
    }

    /// Avant tout calcul de chiffrement : adresse prouvée, et place disponible pour cette adresse.
    fn enter(self: &Arc<Self>, inc: &Incoming) -> Option<impl Drop + Send + use<>> {
        let source = match inc.remote_addr() {
            IncomingAddr::Ip(a) => Source::Ip(match a.ip() {
                // Un abonné IPv6 possède tout un bloc /64 : il compte pour une seule adresse.
                IpAddr::V6(v6) if v6.to_ipv4_mapped().is_none() => IpAddr::V6((u128::from(v6) & !u128::from(u64::MAX)).into()),
                ip => ip,
            }),
            IncomingAddr::Relay { endpoint_id, .. } => Source::Relay(*endpoint_id.as_bytes()),
            _ => Source::Other,
        };
        let mut st = self.lock();
        // Le relais donne déjà l'identité : bannis refusés tout de suite, appareils connus gardent des places.
        let reserve = match source {
            Source::Relay(k) if st.refused(&k, Instant::now()) => return None,
            Source::Relay(k) if st.known.contains(&k) => 16,
            _ => 0,
        };
        let mine = st.sources.get(&source).copied().unwrap_or(0);
        if st.closed || st.handshakes >= MAX_HANDSHAKES + reserve || mine >= MAX_HANDSHAKES_PER_SOURCE {
            return None;
        }
        st.handshakes += 1;
        st.sources.insert(source, mine + 1);
        drop(st);
        Some(Slot(self.clone(), move |st: &mut State| {
            st.handshakes -= 1;
            if let Some(n) = st.sources.get_mut(&source) {
                *n -= 1;
                if *n == 0 {
                    st.sources.remove(&source);
                }
            }
        }))
    }

    /// Identité prouvée par le chiffrement, code pas encore donné.
    fn admit(self: &Arc<Self>, k: Key, conn: &Connection) -> Option<(bool, impl Drop + Send + use<>)> {
        let mut st = self.lock();
        let mine = st.pending.get(&k).copied().unwrap_or(0);
        if st.refused(&k, Instant::now()) || mine >= 2 {
            return None;
        }
        let known = st.known.contains(&k);
        if known {
            if st.pending_known >= MAX_PENDING {
                return None;
            }
            st.pending_known += 1;
        } else {
            // Plein : l'inconnu qui attend depuis le plus longtemps laisse sa place.
            if st.strangers.len() >= MAX_PENDING
                && let Some(old) = st.strangers.pop_front()
            {
                old.close(close::BUSY.into(), b"");
            }
            st.strangers.push_back(conn.clone());
        }
        st.pending.insert(k, mine + 1);
        drop(st);
        let id = conn.stable_id();
        let slot = Slot(self.clone(), move |st: &mut State| {
            if known {
                st.pending_known -= 1;
            } else {
                st.strangers.retain(|c| c.stable_id() != id);
            }
            if let Some(n) = st.pending.get_mut(&k) {
                *n -= 1;
                if *n == 0 {
                    st.pending.remove(&k);
                }
            }
        });
        Some((known, slot))
    }

    async fn connection(self: Arc<Self>, inc: Incoming) {
        let Some(slot) = self.enter(&inc) else { return inc.refuse() };
        let conn = match tokio::time::timeout(HANDSHAKE_TIMEOUT, async { inc.accept().ok()?.await.ok() }).await {
            Ok(Some(c)) => c,
            _ => return,
        };
        let guest = *conn.remote_id().as_bytes();
        let Some((known, pending)) = self.admit(guest, &conn) else { return conn.close(close::DENIED.into(), b"") };
        drop(slot);

        let limit = if known { HELLO_KNOWN } else { HELLO_STRANGER };
        let hello = tokio::time::timeout(limit, async {
            let (tx, mut rx) = conn.accept_bi().await.ok()?;
            Some((tx, wire::recv::<Hello>(&mut rx, limit).await.ok()?))
        });
        let Ok(Some((mut tx, hello))) = hello.await else {
            self.lock().failed(guest, false, Instant::now());
            return conn.close(close::DENIED.into(), b"");
        };
        drop(pending);
        let me = *self.ep.id().as_bytes();
        let Ok(ch) = channel(&conn) else { return conn.close(close::DENIED.into(), b"") };
        let deny = if hello.v != wire::VERSION {
            Some(Deny::Version)
        } else if !proof_ok(&proof(&self.keys.auth, Role::Guest, &ch, &me, &guest), &hello.proof) {
            Some(Deny::Code)
        } else {
            None
        };
        if let Some(reason) = deny {
            self.lock().failed(guest, reason == Deny::Code, Instant::now());
            self.notify();
            let _ = wire::send(&mut tx, &Reply::Deny { reason }).await;
            let _ = tx.finish();
            let _ = tokio::time::timeout(Duration::from_secs(2), tx.stopped()).await;
            return conn.close(close::DENIED.into(), b"");
        }
        let Some(bucket) = self.register(guest, &conn, hello.name.as_deref().and_then(clean_name)) else {
            return conn.close(close::BUSY.into(), b"");
        };
        self.notify();
        let mine = proof(&self.keys.auth, Role::Host, &ch, &me, &guest);
        if wire::send(&mut tx, &Reply::Welcome { proof: hex(&mine), name: self.name.clone() }).await.is_ok() {
            let _ = tx.finish();
            conn.set_max_concurrent_bi_streams(MAX_STREAMS_PER_PEER.into());
            while let Ok((tx, rx)) = conn.accept_bi().await {
                if self.opening(&guest) {
                    tokio::spawn(self.clone().bridge(guest, tx, rx, bucket.clone()));
                }
            }
        }
        self.unregister(&guest, &conn);
        self.notify();
    }

    fn register(&self, k: Key, conn: &Connection, name: Option<String>) -> Option<Arc<Mutex<Bucket>>> {
        let mut st = self.lock();
        if st.refused(&k, Instant::now()) {
            return None;
        }
        let total: usize = st.peers.values().map(|p| p.conns.len()).sum();
        if total >= MAX_CONNS {
            // Plein : une connexion sans joueur en jeu laisse sa place.
            let idle = st.peers.iter().find(|(o, p)| **o != k && p.streams == 0).map(|(o, _)| *o)?;
            for c in st.peers.remove(&idle)?.conns {
                c.close(close::BUSY.into(), b"");
            }
        }
        st.fails.remove(&k);
        st.remember(k);
        let peer = st.peers.entry(k).or_insert_with(|| Peer {
            name: None,
            conns: vec![],
            streams: 0,
            opens: VecDeque::new(),
            bucket: Arc::new(Mutex::new(Bucket::new(GUEST_RATE, GUEST_BURST))),
        });
        peer.name = name;
        // Reconnexion après un changement de réseau : l'ancienne connexion est remplacée.
        if peer.conns.len() >= MAX_CONNS_PER_PEER {
            peer.conns.remove(0).close(close::REPLACED.into(), b"");
        }
        peer.conns.push(conn.clone());
        Some(peer.bucket.clone())
    }

    fn unregister(&self, k: &Key, conn: &Connection) {
        let mut st = self.lock();
        if let Some(p) = st.peers.get_mut(k) {
            p.conns.retain(|c| c.stable_id() != conn.stable_id());
            if p.conns.is_empty() {
                st.peers.remove(k);
            }
        }
    }

    fn opening(&self, k: &Key) -> bool {
        let now = Instant::now();
        let mut st = self.lock();
        let Some(p) = st.peers.get_mut(k) else { return false };
        if recent(&mut p.opens, now) >= MAX_OPENS_PER_MIN {
            return false;
        }
        p.opens.push_back(now);
        true
    }

    fn streams(&self, k: &Key, up: bool) {
        if let Some(p) = self.lock().peers.get_mut(k) {
            p.streams = if up { p.streams + 1 } else { p.streams.saturating_sub(1) };
        }
        self.notify();
    }

    /// Un flux = une connexion Minecraft. Rien n'atteint le serveur avant un vrai premier paquet Minecraft.
    async fn bridge(self: Arc<Self>, k: Key, tx: SendStream, mut rx: RecvStream, bucket: Arc<Mutex<Bucket>>) {
        let mut first = Vec::with_capacity(256);
        let ok = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
            loop {
                match check_handshake(&first) {
                    Check::Ok => return true,
                    Check::Bad => return false,
                    Check::More => {}
                }
                let mut buf = [0u8; 512];
                match rx.read(&mut buf).await {
                    Ok(Some(n)) => first.extend_from_slice(&buf[..n]),
                    _ => return false,
                }
            }
        });
        if !ok.await.unwrap_or(false) {
            return;
        }
        let Ok(Ok(mut mc)) = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect((Ipv4Addr::LOCALHOST, self.mc_port))).await else { return };
        let _ = mc.set_nodelay(true);
        if mc.write_all(&first).await.is_err() {
            return;
        }
        self.streams(&k, true);
        let (r, w) = mc.split();
        join(rx, w, r, tx, Some(&bucket)).await;
        self.streams(&k, false);
    }

    async fn announce(&self) {
        // Fiche publiée par quelqu'un d'autre avec le même code ? Lui seul peut la signer s'il connaît le code.
        if let Ok(Found::At(a)) = self.net.find(&self.keys).await
            && a.id != self.ep.id()
        {
            self.warn(Warning::Impostor, true);
        }
        let ok = self.net.announce(&self.ep, &self.keys, true).await.is_ok();
        self.warn(Warning::Directory, !ok);
    }
}

/// Copie dans un sens, au débit permis, puis signale la fin à l'autre bout.
async fn pump(mut r: impl AsyncRead + Unpin, mut w: impl AsyncWrite + Unpin, bucket: Option<&Mutex<Bucket>>) {
    let mut buf = vec![0u8; 32 * 1024];
    while let Ok(n @ 1..) = r.read(&mut buf).await {
        if let Some(b) = bucket {
            let wait = b.lock().unwrap_or_else(|e| e.into_inner()).take(n, Instant::now());
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
        if w.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
    let _ = w.shutdown().await;
}

/// Relie les deux sens. Dès qu'un côté ferme, l'autre a une seconde pour vider ses derniers octets
/// (le message « Tu as été expulsé » de Minecraft arrive juste avant la fermeture).
pub(crate) async fn join(in_r: impl AsyncRead + Unpin, in_w: impl AsyncWrite + Unpin, out_r: impl AsyncRead + Unpin, out_w: impl AsyncWrite + Unpin, bucket: Option<&Mutex<Bucket>>) {
    let up = pump(in_r, in_w, bucket);
    let down = pump(out_r, out_w, None);
    tokio::pin!(up, down);
    let grace = Duration::from_secs(1);
    tokio::select! {
        () = &mut up => { let _ = tokio::time::timeout(grace, down).await; }
        () = &mut down => { let _ = tokio::time::timeout(grace, up).await; }
    }
}

impl Host {
    pub async fn start(net: Net, o: HostOptions) -> Result<Self, String> {
        let code = o.code;
        let keys = tokio::task::spawn_blocking(move || code.derive()).await.map_err(|e| e.to_string())?;
        let ep = net.endpoint(&o.seed, true).await?;
        let mut known: VecDeque<Key> = o.known.into();
        known.truncate(MAX_KNOWN);
        let inner = Arc::new(Inner {
            net,
            ep,
            keys,
            mc_port: o.mc_port,
            name: clean_name(&o.server_name).unwrap_or_default(),
            state: Mutex::new(State { accepting: o.accepting, banned: o.banned, known, ..Default::default() }),
            changed: watch::Sender::new(()),
        });
        let accept = tokio::spawn({
            let inner = inner.clone();
            async move {
                while let Some(inc) = inner.ep.accept().await {
                    // Adresse IP pas encore prouvée : l'expéditeur doit d'abord répondre (contre l'usurpation).
                    if matches!(inc.remote_addr(), IncomingAddr::Ip(_)) && !inc.remote_addr_validated() {
                        let _ = inc.retry();
                        continue;
                    }
                    tokio::spawn(inner.clone().connection(inc));
                }
            }
        });
        if inner.net.is_public() {
            let _ = tokio::time::timeout(Duration::from_secs(10), inner.ep.online()).await;
        }
        inner.announce().await;
        let renew = tokio::spawn({
            let inner = inner.clone();
            async move {
                let mut addr = inner.ep.watch_addr();
                let mut last: Vec<_> = inner.ep.addr().relay_urls().cloned().collect();
                loop {
                    let retry = inner.lock().warnings.contains(&Warning::Directory);
                    let wait = tokio::time::sleep(if retry { Duration::from_secs(15) } else { ANNOUNCE_EVERY });
                    tokio::pin!(wait);
                    // Nouveau relais (changement de réseau) : annoncé tout de suite.
                    loop {
                        tokio::select! {
                            () = &mut wait => break,
                            a = addr.updated() => {
                                let Ok(a) = a else { return };
                                let now: Vec<_> = a.relay_urls().cloned().collect();
                                if now != last { last = now; break; }
                            }
                        }
                    }
                    inner.announce().await;
                }
            }
        });
        Ok(Self { inner, tasks: vec![accept, renew] })
    }

    pub fn key(&self) -> Key {
        *self.inner.ep.id().as_bytes()
    }

    /// Prévient à chaque changement (invités, appareils connus, avertissements).
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.inner.changed.subscribe()
    }

    pub fn stopped(&self) -> bool {
        self.inner.lock().closed
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        self.inner.lock().peers.iter().map(|(k, p)| PeerInfo { key: *k, name: p.name.clone(), streams: p.streams }).collect()
    }

    pub fn known(&self) -> Vec<Key> {
        self.inner.lock().known.iter().copied().collect()
    }

    pub fn warnings(&self) -> HashSet<Warning> {
        self.inner.lock().warnings.clone()
    }

    pub fn set_accepting(&self, on: bool) {
        self.inner.lock().accepting = on;
    }

    pub fn kick(&self, k: &Key) {
        self.drop_peer(k, close::KICKED);
    }

    pub fn ban(&self, k: Key, on: bool) {
        let mut st = self.inner.lock();
        if on {
            st.banned.insert(k);
            st.known.retain(|x| *x != k);
        } else {
            st.banned.remove(&k);
        }
        drop(st);
        if on {
            self.drop_peer(&k, close::DENIED);
        }
    }

    fn drop_peer(&self, k: &Key, reason: u32) {
        let gone = self.inner.lock().peers.remove(k);
        for c in gone.into_iter().flat_map(|p| p.conns) {
            c.close(reason.into(), b"");
        }
        self.inner.notify();
    }

    /// Retire la fiche de l'annuaire et prévient les invités : ils le voient tout de suite.
    pub async fn stop(&self) {
        let peers = {
            let mut st = self.inner.lock();
            st.closed = true;
            std::mem::take(&mut st.peers)
        };
        for t in &self.tasks {
            t.abort();
        }
        for c in peers.into_values().flat_map(|p| p.conns) {
            c.close(close::STOPPED.into(), b"");
        }
        self.inner.notify();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.inner.net.announce(&self.inner.ep, &self.inner.keys, false)).await;
        // Les joueurs sont déjà prévenus : un réseau qui vient de disparaître ne retient pas la fermeture.
        let _ = tokio::time::timeout(Duration::from_secs(3), self.inner.ep.close()).await;
    }
}
