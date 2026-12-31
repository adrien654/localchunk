use iroh::Watcher;
use lc_coeur::net::Net;
use lc_coeur::wire::ALPN;
use std::time::Duration;

fn seed() -> [u8; 32] {
    let mut s = [0; 32];
    getrandom::fill(&mut s).unwrap();
    s
}

struct Seen {
    host_ips: usize,
    direct: bool,
    guest_sees: Vec<String>,
    host_sees: Vec<String>,
}

async fn meet(host_hidden: bool, guest_hidden: bool) -> Seen {
    let net = Net::public();
    let host = net.endpoint(&seed(), true, host_hidden).await.unwrap();
    let guest = net.endpoint(&seed(), false, guest_hidden).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(host.online(), guest.online()) }).await.expect("relais joignable");
    let mut to = iroh::EndpointAddr::new(host.id());
    for r in host.watch_addr().get().relay_urls() { to = to.with_relay_url(r.clone()); }
    let h = host.clone();
    let accept = tokio::spawn(async move { h.accept().await.unwrap().accept().unwrap().await.unwrap() });
    let c = tokio::time::timeout(Duration::from_secs(20), guest.connect(to, ALPN)).await.unwrap().unwrap();
    let s = accept.await.unwrap();
    tokio::time::sleep(Duration::from_secs(8)).await;
    let list = |c: &iroh::endpoint::Connection| c.paths().iter().map(|p| format!("{:?}", p.remote_addr())).collect::<Vec<_>>();
    let out = Seen { host_ips: host.watch_addr().get().ip_addrs().count(), direct: c.paths().iter().any(|p| p.is_ip()), guest_sees: list(&c), host_sees: list(&s) };
    c.close(0u32.into(), b"");
    tokio::join!(host.close(), guest.close());
    out
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "passe par le vrai réseau P2P"]
async fn adresse_ip_masquee() {
    let (open, host, guest, both) = tokio::join!(meet(false, false), meet(true, false), meet(false, true), meet(true, true));
    assert!(open.direct && open.host_ips > 0, "témoin : la connexion directe doit marcher ici : {:?}", open.guest_sees);
    for (what, s) in [("hôte masqué", &host), ("invité masqué", &guest), ("les deux", &both)] {
        assert!(!s.direct, "{what} : {:?}", s.guest_sees);
        assert!(s.guest_sees.iter().chain(&s.host_sees).all(|a| a.contains("Relay")), "{what} : {:?} {:?}", s.guest_sees, s.host_sees);
        assert!(!s.guest_sees.is_empty() && !s.host_sees.is_empty());
    }
    assert_eq!((host.host_ips, both.host_ips), (0, 0));
}
