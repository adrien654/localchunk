//! Hôte d'essai : relie un serveur Minecraft local au P2P, sans fenêtre.
//! Usage : hote <port Minecraft> <dossier de sortie> [public]
//! Écrit le lien dans <dossier>/lien.txt. S'arrête quand <dossier>/stop apparaît.
use lc_coeur::code::{Code, Invite};
use lc_coeur::host::{Host, HostOptions};
use lc_coeur::net::Net;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Annuaire local minimal : PUT et GET /pkarr/<clé>.
async fn directory() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/pkarr", l.local_addr().unwrap());
    let cards: Arc<Mutex<HashMap<String, Vec<u8>>>> = Default::default();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let cards = cards.clone();
            tokio::spawn(async move {
                let mut b = vec![];
                let head = loop {
                    if s.read_buf(&mut b).await.ok()? == 0 { return None; }
                    if let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n") { break i; }
                };
                let raw = String::from_utf8_lossy(&b[..head]).into_owned();
                let key = raw.split(' ').nth(1)?.rsplit('/').next()?.to_owned();
                let len: usize = raw.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ")?.trim().parse().ok()).unwrap_or(0);
                while b.len() < head + 4 + len { if s.read_buf(&mut b).await.ok()? == 0 { return None; } }
                let (st, body) = if raw.starts_with("PUT") {
                    cards.lock().unwrap().insert(key, b[head + 4..].to_vec());
                    ("204 No Content", vec![])
                } else {
                    cards.lock().unwrap().get(&key).map_or(("404 Not Found", vec![]), |c| ("200 OK", c.clone()))
                };
                let mut out = format!("HTTP/1.1 {st}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes();
                out.extend(body);
                s.write_all(&out).await.ok()
            });
        }
    });
    url
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&a[2]);
    let public = a.get(3).is_some_and(|x| x == "public");
    std::fs::create_dir_all(dir).unwrap();
    let _ = std::fs::remove_file(dir.join("stop"));
    let net = if public {
        Net::public()
    } else {
        let url = directory().await;
        std::fs::write(dir.join("annuaire.txt"), &url).unwrap();
        Net::local(url.parse().unwrap())
    };
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).unwrap();
    let code = Code::generate();
    let o = || HostOptions { seed, code: code.clone(), mc_port: a[1].parse().unwrap(), server_name: "Serveur d'essai".into(), banned: Default::default(), known: vec![], accepting: true };
    let mut host = Host::start(net.clone(), o()).await.unwrap();
    let link = Invite { host: Some(host.key()), code: code.clone(), name: Some("Serveur d'essai".into()) }.link();
    std::fs::write(dir.join("code.txt"), code.as_str()).unwrap();
    std::fs::write(dir.join("lien.txt"), link).unwrap();
    println!("prêt, avertissements : {:?}", host.warnings());
    let mut seen = vec![];
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let now: Vec<_> = host.peers().into_iter().map(|p| (p.name, p.streams)).collect();
        if now != seen {
            println!("invités : {now:?}");
            seen = now;
        }
        // « redemarre » : l'hôte s'arrête 3 s puis revient avec la même identité.
        if std::fs::remove_file(dir.join("redemarre")).is_ok() {
            host.stop().await;
            println!("hôte arrêté");
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            host = Host::start(net.clone(), o()).await.unwrap();
            println!("hôte revenu");
        }
        if dir.join("stop").exists() {
            return host.stop().await;
        }
    }
}
