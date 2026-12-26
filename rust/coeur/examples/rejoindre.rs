//! Mesure l'arrivée d'un joueur sur l'hôte d'essai, par le réseau public.
//! Usage : rejoindre <dossier de l'hôte d'essai>
use lc_coeur::code::Invite;
use lc_coeur::guest::{Guest, Minecraft};
use lc_coeur::net::Net;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

fn guest() -> Guest {
    let mut s = Zeroizing::new([0; 32]);
    getrandom::fill(s.as_mut()).unwrap();
    Guest::new(Net::public(), s)
}

async fn go(g: &Guest, i: Invite, what: &str) {
    let t = Instant::now();
    if let Err(e) = g.join(i, None, 0).await {
        return println!("{what} : ÉCHEC, {e}");
    }
    let joined = t.elapsed().as_millis();
    let mut v = g.subscribe();
    let up = tokio::time::timeout(Duration::from_secs(10), v.wait_for(|v| matches!(v.minecraft, Minecraft::Up { .. }))).await.is_ok();
    let seen = t.elapsed().as_millis();
    tokio::time::sleep(Duration::from_secs(1)).await;
    println!("{what} : connecté en {joined} ms, Minecraft vu ({up}) en {seen} ms, {}", if g.subscribe().borrow().relayed { "par relais" } else { "en direct" });
    g.leave().await;
}

#[tokio::main]
async fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let read = |f: &str| Invite::parse(&std::fs::read_to_string(std::path::Path::new(&dir).join(f)).unwrap()).unwrap();
    go(&guest(), read("code.txt"), "code seul, à froid").await;
    go(&guest(), Invite { name: None, ..read("lien.txt") }, "lien, à froid").await;
    for _ in 0..2 {
        let g = guest();
        g.prepare(read("code.txt")).await;
        go(&g, read("code.txt"), "code seul, préparé pendant la saisie").await;
    }
    let t = Instant::now();
    let e = guest().join(Invite { host: None, code: lc_coeur::code::Code::generate(), name: None }, None, 0).await.err();
    println!("code inconnu : « {} » en {} ms", e.map_or("?", |e| e.message), t.elapsed().as_millis());
}
