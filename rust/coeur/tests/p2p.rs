//! Hôte et invité réels, reliés par un annuaire local : rien ne sort du PC. Le « serveur Minecraft » est un
//! faux serveur qui compte ce qui lui parvient et répond au test de statut.
use iroh::endpoint::Connection;
use lc_coeur::code::{Code, Invite, Keys, Role, hex, proof};
use lc_coeur::guest::{Guest, Minecraft, Phase};
use lc_coeur::host::{Host, HostOptions, Key, Warning};
use lc_coeur::net::{Net, channel};
use lc_coeur::wire::{self, ALPN, Hello, Reply};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use zeroize::Zeroizing;

const STATUS: &[u8] = br#"{"version":{"name":"1.21.4"},"players":{"online":3,"max":20}}"#;

/// Annuaire local (mêmes requêtes que le vrai : PUT et GET /pkarr/<clé>, 404 si absent). Il ne vérifie RIEN :
/// c'est à LocalChunk de refuser une fiche falsifiée.
#[derive(Clone)]
struct Directory {
    url: String,
    cards: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

impl Directory {
    async fn run() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let me = Self { url: format!("http://127.0.0.1:{}/pkarr", l.local_addr().unwrap().port()), cards: Default::default() };
        let cards = me.cards.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let cards = cards.clone();
                tokio::spawn(async move {
                    let mut b = vec![];
                    let head = loop {
                        if s.read_buf(&mut b).await.ok()? == 0 { return None; }
                        if let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n") { break i; }
                    };
                    let text = String::from_utf8_lossy(&b[..head]).to_lowercase();
                    let raw = String::from_utf8_lossy(&b[..head]).into_owned();
                    let key = raw.split(' ').nth(1)?.rsplit('/').next()?.to_owned();
                    let len: usize = text.lines().find_map(|l| l.strip_prefix("content-length: ")?.trim().parse().ok()).unwrap_or(0);
                    while b.len() < head + 4 + len { if s.read_buf(&mut b).await.ok()? == 0 { return None; } }
                    let (st, body) = if raw.starts_with("PUT") {
                        cards.lock().unwrap().insert(key, b[head + 4..].to_vec());
                        ("204 No Content", vec![])
                    } else {
                        match cards.lock().unwrap().get(&key) { Some(c) => ("200 OK", c.clone()), None => ("404 Not Found", vec![]) }
                    };
                    let mut out = format!("HTTP/1.1 {st}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes();
                    out.extend(body);
                    s.write_all(&out).await.ok()
                });
            }
        });
        me
    }
}

struct Mc {
    port: u16,
    conns: Arc<AtomicUsize>,
}

/// Répond au statut ; sinon renvoie ce qu'il reçoit après le premier paquet.
async fn minecraft() -> Mc {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (port, conns) = (l.local_addr().unwrap().port(), Arc::new(AtomicUsize::new(0)));
    let n = conns.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            n.fetch_add(1, SeqCst);
            tokio::spawn(async move {
                let len = s.read_u8().await.ok()?;
                let mut p = vec![0u8; len as usize];
                s.read_exact(&mut p).await.ok()?;
                if p.last() == Some(&1) {
                    let mut out = vec![(STATUS.len() + 2) as u8, 0, STATUS.len() as u8];
                    out.extend(STATUS);
                    s.write_all(&out).await.ok()?;
                    let _ = s.read(&mut [0; 64]).await;
                } else {
                    let (mut r, mut w) = s.split();
                    tokio::io::copy(&mut r, &mut w).await.ok()?;
                    w.shutdown().await.ok()?;
                }
                Some(())
            });
        }
    });
    Mc { port, conns }
}

fn login() -> Vec<u8> {
    let mut b = vec![16, 0, 0xff, 0x05, 9];
    b.extend(b"localhost\x63\xdd\x02");
    b
}

struct World {
    dir: Directory,
    net: Net,
    mc: Mc,
    code: Code,
    seed: Key,
}

impl World {
    async fn new() -> Self {
        let dir = Directory::run().await;
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        Self { net: Net::local(dir.url.parse().unwrap()), dir, mc: minecraft().await, code: Code::generate(), seed }
    }
    fn options(&self) -> HostOptions {
        HostOptions { seed: self.seed, code: self.code.clone(), mc_port: self.mc.port, server_name: "Serveur d'Été".into(), banned: Default::default(), known: vec![], accepting: true }
    }
    async fn host(&self) -> Host {
        Host::start(self.net.clone(), self.options()).await.unwrap()
    }
    fn guest(&self) -> Guest {
        let mut s = Zeroizing::new([0; 32]);
        getrandom::fill(s.as_mut()).unwrap();
        Guest::new(self.net.clone(), s)
    }
    fn by_code(&self) -> Invite {
        Invite { host: None, code: self.code.clone(), name: None }
    }
    fn link(&self, host: &Host) -> Invite {
        Invite { host: Some(host.key()), code: self.code.clone(), name: None }
    }
}

async fn until(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while !ok() {
        assert!(t.elapsed() < Duration::from_secs(secs), "jamais arrivé : {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Partie complète à travers le pont : octets renvoyés à l'identique.
async fn play(port: u16, size: usize) -> bool {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(&login()).await.unwrap();
    let data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
    let (mut r, mut w) = s.split();
    let send = async { w.write_all(&data).await.is_ok() && w.shutdown().await.is_ok() };
    let recv = async {
        let mut back = Vec::new();
        tokio::time::timeout(Duration::from_secs(20), r.read_to_end(&mut back)).await.is_ok() && back == data
    };
    tokio::join!(send, recv).1
}

#[tokio::test(flavor = "multi_thread")]
async fn parcours_complet_par_code_puis_par_lien() {
    let w = World::new().await;
    let h = w.host().await;
    let g = w.guest();
    let j = g.join(w.by_code(), Some("Alex".into()), 0).await.unwrap();
    assert_eq!((j.host, j.server_name.as_deref()), (h.key(), Some("Serveur d'Été")));
    let v = g.subscribe().borrow().clone();
    assert_eq!(v.phase, Phase::Connected);
    let port = v.port.unwrap();
    let rx = g.subscribe();
    until("statut Minecraft", 5, || matches!(rx.borrow().minecraft, Minecraft::Up { .. })).await;
    assert_eq!(rx.borrow().minecraft, Minecraft::Up { version: Some("1.21.4".into()), online: Some(3), max: Some(20) });
    assert!(play(port, 3 << 20).await, "données abîmées");
    assert_eq!(h.peers()[0].name.as_deref(), Some("Alex"));
    assert_eq!(h.known().len(), 1);
    until("compteurs à zéro", 3, || rx.borrow().connections == 0 && h.peers()[0].streams == 0).await;
    g.leave().await;
    until("départ vu par l'hôte", 3, || h.peers().is_empty()).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err(), "port local encore ouvert");
    assert_eq!(g.join(w.link(&h), None, 0).await.unwrap().host, h.key());
}

#[tokio::test(flavor = "multi_thread")]
async fn mauvais_code_refuse_sans_toucher_minecraft() {
    let w = World::new().await;
    let h = w.host().await;
    let g = w.guest();
    let wrong = Invite { host: Some(h.key()), code: Code::generate(), name: None };
    assert_eq!(g.join(wrong, None, 0).await.err().unwrap().message, "Code refusé par le serveur.");
    let nobody = Invite { host: None, code: Code::generate(), name: None };
    assert_eq!(g.join(nobody, None, 0).await.err().unwrap().message, "Aucun serveur trouvé avec ce code.");
    assert_eq!(g.subscribe().borrow().phase, Phase::Idle);
    assert!(w.mc.conns.load(SeqCst) == 0 && h.peers().is_empty() && h.known().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn lien_vers_un_autre_hote_refuse() {
    // Deux hôtes, même code : le lien mène au bon, jamais à l'autre. L'hôte légitime est prévenu.
    let w = World::new().await;
    let real = w.host().await;
    let fake = Host::start(w.net.clone(), HostOptions { seed: [7; 32], ..w.options() }).await.unwrap();
    assert!(fake.warnings().contains(&Warning::Impostor));
    let g = w.guest();
    assert_eq!(g.join(w.link(&real), None, 0).await.unwrap().host, real.key());
    // Hôte qui connaît l'adresse mais pas le code.
    let blind = Host::start(w.net.clone(), HostOptions { seed: [8; 32], code: Code::generate(), ..w.options() }).await.unwrap();
    assert!(g.join(w.link(&blind), None, 0).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn annuaire_malveillant() {
    let w = World::new().await;
    let h = w.host().await;
    let id = iroh::SecretKey::from_bytes(&w.code.derive().rendezvous).public().to_z32();
    let good = w.dir.cards.lock().unwrap()[&id].clone();
    // Fiche d'un autre code, fiche modifiée d'un octet, fiche vide ou absurde : jamais suivies.
    let other = Host::start(w.net.clone(), HostOptions { seed: [9; 32], code: Code::generate(), ..w.options() }).await.unwrap();
    let foreign = w.dir.cards.lock().unwrap().iter().find(|(k, _)| **k != id && **k != h_id(&h) && **k != h_id(&other)).unwrap().1.clone();
    let mut flipped = good.clone();
    *flipped.last_mut().unwrap() ^= 1;
    for bad in [foreign, flipped, vec![], vec![0xff; 1100], good[..70].to_vec()] {
        w.dir.cards.lock().unwrap().insert(id.clone(), bad);
        assert!(w.guest().join(w.by_code(), None, 0).await.is_err());
    }
    assert!(other.peers().is_empty() && h.peers().is_empty());
    w.dir.cards.lock().unwrap().insert(id, good);
    w.guest().join(w.by_code(), None, 0).await.unwrap();
}

fn h_id(h: &Host) -> String {
    iroh::PublicKey::from_bytes(&h.key()).unwrap().to_z32()
}

#[tokio::test(flavor = "multi_thread")]
async fn banni_expulse_et_accueil_ferme() {
    let w = World::new().await;
    let h = w.host().await;
    let g = w.guest();
    g.join(w.by_code(), None, 0).await.unwrap();
    let rx = g.subscribe();
    until("joignable", 5, || matches!(rx.borrow().minecraft, Minecraft::Up { .. })).await;
    let key = h.peers()[0].key;
    h.kick(&key);
    until("expulsion vue", 3, || matches!(rx.borrow().minecraft, Minecraft::HostLost(_))).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(h.peers().is_empty(), "un expulsé ne revient pas tout seul");
    g.probe().await;
    until("retour demandé par le joueur", 5, || !h.peers().is_empty()).await;
    // Accueil fermé : l'appareil connu passe, l'inconnu non.
    h.set_accepting(false);
    g.join(w.link(&h), None, 0).await.unwrap();
    assert!(w.guest().join(w.link(&h), None, 0).await.is_err());
    h.ban(key, true);
    until("banni coupé", 3, || h.peers().is_empty()).await;
    assert!(g.join(w.link(&h), None, 0).await.is_err() && h.known().is_empty());
    h.ban(key, false);
    h.set_accepting(true);
    g.join(w.link(&h), None, 0).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn hote_redemarre_reconnexion_automatique() {
    let w = World::new().await;
    let h = w.host().await;
    let g = w.guest();
    g.join(w.by_code(), None, 0).await.unwrap();
    let rx = g.subscribe();
    until("joignable", 5, || matches!(rx.borrow().minecraft, Minecraft::Up { .. })).await;
    let port = rx.borrow().port.unwrap();
    let link = w.link(&h);
    let t = Instant::now();
    h.stop().await;
    until("arrêt vu", 3, || matches!(rx.borrow().minecraft, Minecraft::HostLost(_))).await;
    println!("arrêt de l'hôte vu par le joueur en {} ms", t.elapsed().as_millis());
    // Code seul, hôte arrêté : réponse immédiate, pas d'attente.
    let t = Instant::now();
    assert_eq!(w.guest().join(w.by_code(), None, 0).await.err().unwrap().message, "Aucun serveur trouvé avec ce code.");
    // Bien moins que les délais du réseau, même sur un PC surchargé.
    assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    // Lien vers un hôte éteint : réponse rapide aussi.
    let t = Instant::now();
    assert!(w.guest().join(link, None, 0).await.is_err());
    assert!(t.elapsed() < Duration::from_secs(12), "{:?}", t.elapsed());
    let _h = w.host().await;
    let t = Instant::now();
    until("reconnexion", 7, || matches!(rx.borrow().minecraft, Minecraft::Up { .. })).await;
    println!("hôte revenu : joueur reconnecté en {} ms", t.elapsed().as_millis());
    assert_eq!(rx.borrow().port, Some(port), "même adresse dans Minecraft");
    assert!(play(port, 100_000).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn preparation_accelere_et_reste_silencieuse() {
    let w = World::new().await;
    let h = w.host().await;
    let cold = w.guest();
    let t = Instant::now();
    cold.join(w.by_code(), None, 0).await.unwrap();
    let cold = t.elapsed();
    let g = w.guest();
    g.prepare(w.by_code()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.peers().len(), 1, "la préparation ne contacte pas l'hôte");
    let t = Instant::now();
    g.join(w.by_code(), None, 0).await.unwrap();
    println!("rejoindre : {} ms à froid, {} ms préparé", cold.as_millis(), t.elapsed().as_millis());
    assert!(t.elapsed() < cold);
}

#[tokio::test(flavor = "multi_thread")]
async fn annulation_immediate() {
    let w = World::new().await;
    let g = w.guest();
    // Hôte annoncé à une adresse qui ne répond jamais.
    let mute = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let key = iroh::SecretKey::generate();
    let card = iroh::address_lookup::EndpointInfo::new(key.public()).with_ip_addrs(vec![mute.local_addr().unwrap()]).to_pkarr_signed_packet(&key, 30).unwrap();
    w.dir.cards.lock().unwrap().insert(key.public().to_z32(), card.to_relay_payload().to_vec());
    let ghost = Invite { host: Some(*key.public().as_bytes()), code: Code::generate(), name: None };
    let task = tokio::spawn({ let g = g.clone(); async move { g.join(ghost, None, 0).await.is_ok() } });
    let rx = g.subscribe();
    until("connexion en cours", 5, || rx.borrow().phase == Phase::Connecting).await;
    task.abort();
    until("retour à l'accueil", 1, || rx.borrow().phase == Phase::Idle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn identite_differente_pour_chaque_hote() {
    let (a, b) = (World::new().await, World::new().await);
    let (ha, hb) = (a.host().await, b.host().await);
    let seed = Zeroizing::new([5; 32]);
    let (ga, gb) = (Guest::new(a.net.clone(), seed.clone()), Guest::new(b.net.clone(), seed.clone()));
    ga.join(a.by_code(), None, 0).await.unwrap();
    gb.join(b.by_code(), None, 0).await.unwrap();
    assert_ne!(ha.peers()[0].key, hb.peers()[0].key);
    // Stable pour un même hôte : il peut bannir.
    let first = ha.peers()[0].key;
    ga.leave().await;
    Guest::new(a.net.clone(), seed).join(a.by_code(), None, 0).await.unwrap();
    assert_eq!(ha.known(), vec![first]);
}

// ---------------------------------------------------------------------------
// Attaquant qui parle le protocole à la main.
// ---------------------------------------------------------------------------
struct Raw {
    ep: iroh::Endpoint,
    keys: Keys,
}

impl Raw {
    async fn new(w: &World, code: &Code) -> Self {
        let mut s = [0; 32];
        getrandom::fill(&mut s).unwrap();
        Self { ep: w.net.endpoint(&s, false).await.unwrap(), keys: code.derive() }
    }
    async fn connect(&self, w: &World, h: &Host) -> Option<Connection> {
        let a = w.net.locate(&h.key()).await?;
        tokio::time::timeout(Duration::from_secs(5), self.ep.connect(a, ALPN)).await.ok()?.ok()
    }
    async fn auth(&self, c: &Connection, h: &Host, v: u32) -> Option<Reply> {
        let ch = channel(c).ok()?;
        let p = proof(&self.keys.auth, Role::Guest, &ch, &h.key(), self.ep.id().as_bytes());
        self.say(c, &serde_json::to_vec(&Hello { v, proof: hex(&p), name: None }).unwrap()).await
    }
    async fn say(&self, c: &Connection, body: &[u8]) -> Option<Reply> {
        let (mut tx, mut rx) = c.open_bi().await.ok()?;
        tx.write_all(&(body.len() as u16).to_be_bytes()).await.ok()?;
        tx.write_all(body).await.ok()?;
        wire::recv(&mut rx, Duration::from_secs(5)).await.ok()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_pieges_et_preuve_rejouee() {
    let w = World::new().await;
    let h = w.host().await;
    let a = Raw::new(&w, &w.code).await;
    for junk in [&b"{}"[..], b"null", b"[]", b"{\"v\":2,\"proof\":7}", &[0xff; 2000], &[b'['; 2048], &[b' '; 5000]] {
        let c = a.connect(&w, &h).await.unwrap();
        assert!(!matches!(a.say(&c, junk).await, Some(Reply::Welcome { .. })));
    }
    // Preuve valable volée sur une session, rejouée sur une autre par le même appareil.
    let c1 = a.connect(&w, &h).await.unwrap();
    let old = proof(&a.keys.auth, Role::Guest, &channel(&c1).unwrap(), &h.key(), a.ep.id().as_bytes());
    let c2 = a.connect(&w, &h).await.unwrap();
    let hello = serde_json::to_vec(&Hello { v: wire::VERSION, proof: hex(&old), name: None }).unwrap();
    assert!(matches!(a.say(&c2, &hello).await, Some(Reply::Deny { .. })));
    assert!(matches!(a.auth(&c1, &h, 99).await, Some(Reply::Deny { reason: wire::Deny::Version })));
    assert_eq!(w.mc.conns.load(SeqCst), 0);
    // L'hôte marche toujours.
    w.guest().join(w.by_code(), None, 0).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_authentifie_mais_malveillant() {
    let w = World::new().await;
    let h = w.host().await;
    let a = Raw::new(&w, &w.code).await;
    let c = a.connect(&w, &h).await.unwrap();
    // Flux ouvert AVANT de donner le code : un seul est permis, l'hôte n'en traite pas d'autre.
    assert!(matches!(a.auth(&c, &h, wire::VERSION).await, Some(Reply::Welcome { .. })));
    for bad in [&b"GET / HTTP/1.1\r\n\r\n"[..], b"SSH-2.0-x\r\n", &[11, 0, 1, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0, 1, 1]] {
        let (mut tx, mut rx) = c.open_bi().await.unwrap();
        tx.write_all(bad).await.unwrap();
        assert_eq!(rx.read(&mut [0; 16]).await.ok().flatten(), None);
    }
    assert_eq!(w.mc.conns.load(SeqCst), 0, "rien d'autre que Minecraft n'atteint le serveur");
    // Huit parties ouvertes au plus à la fois.
    let mut open = vec![];
    for _ in 0..8 {
        let (mut tx, rx) = c.open_bi().await.unwrap();
        tx.write_all(&login()).await.unwrap();
        open.push((tx, rx));
    }
    assert!(tokio::time::timeout(Duration::from_millis(500), c.open_bi()).await.is_err(), "9e flux accepté");
    until("huit parties", 3, || w.mc.conns.load(SeqCst) == 8).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn foule_muette_ne_bloque_personne() {
    let w = World::new().await;
    let h = w.host().await;
    let friend = w.guest();
    friend.join(w.by_code(), None, 0).await.unwrap();
    friend.leave().await;
    // 60 identités qui se connectent sans jamais donner de code (32 places d'attente pour les inconnus).
    let mut crowd = vec![];
    for _ in 0..60 {
        let r = Raw::new(&w, &w.code).await;
        if let Some(c) = r.connect(&w, &h).await {
            crowd.push((r, c));
        }
    }
    assert!(crowd.len() > 32, "la foule doit dépasser les places ({})", crowd.len());
    let t = Instant::now();
    friend.join(w.link(&h), None, 0).await.unwrap();
    w.guest().join(w.by_code(), None, 0).await.unwrap();
    println!("ami connu et nouvel ami entrés en {} ms malgré {} connexions muettes", t.elapsed().as_millis(), crowd.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn devineur_de_codes_bloque() {
    let w = World::new().await;
    let h = w.host().await;
    let a = Raw::new(&w, &Code::generate()).await;
    let mut denied = 0;
    for _ in 0..40 {
        let Some(c) = a.connect(&w, &h).await else { break };
        if !matches!(a.auth(&c, &h, wire::VERSION).await, Some(Reply::Deny { .. })) {
            break;
        }
        denied += 1;
    }
    assert_eq!(denied, 20, "même identité : 20 essais par minute");
    w.guest().join(w.by_code(), None, 0).await.unwrap();
}
