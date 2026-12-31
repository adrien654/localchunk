use lc_gestion::anticheat::{GrimMode, Protections};
use lc_gestion::backups::Part;
use lc_gestion::manage::Act;
use lc_gestion::manager::{Manager, NewServer, Paths, Started};
use lc_gestion::model::{NetworkMode, ServerType, Status};
use lc_gestion::text::Result;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn check(what: &str, ok: bool) {
    println!("{} {what}", if ok { "OK " } else { "KO " });
}

async fn wait(m: &Manager, id: &str, st: Status, secs: u64) -> bool {
    let mut c = m.subscribe();
    tokio::time::timeout(Duration::from_secs(secs), async {
        loop {
            let s = m.view(id).unwrap().status;
            if s == st { return true; }
            if s == Status::Crashed { return false; }
            let _ = c.changed().await;
        }
    })
    .await
    .unwrap_or(false)
}

async fn run(m: &Manager, id: &str) -> Result<bool> {
    m.start(id, false).await?;
    Ok(wait(m, id, Status::Running, 240).await)
}

fn said(m: &Manager, id: &str, t: &str) -> bool {
    m.lines(id, 0).iter().any(|l| l.text.contains(t))
}

#[tokio::main]
async fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let root = PathBuf::from(&a[1]);
    let kind = ServerType::ALL.into_iter().find(|k| k.id() == a[2]).unwrap();
    let paths = || Paths { data: root.join("données"), servers: root.join("Serveurs é"), backups: root.join("backups") };
    let m = Manager::load(paths())?;
    let mc = if a[3] == "recent" { lc_gestion::versions::list_minecraft(kind).await?.into_iter().find(|v| v.stable).unwrap().id } else { a[3].clone() };
    let t = Instant::now();
    let id = m.create(NewServer { name: format!("Été {}", kind.label()), kind, mc: mc.clone(), loader: None, ram_mb: 2048, eula: true, webhook: None }).await?;
    let c = m.cfg(&id)?;
    println!("{} {mc} {:?} créé en {:.1} s, Java {}, port {}", kind.label(), c.loader_version, t.elapsed().as_secs_f32(), c.java_major, c.port);
    check("créé en Wi-Fi local avec whitelist", c.network == NetworkMode::Lan && m.view(&id)?.whitelist);
    m.set_network(&id, NetworkMode::Localhost).await?;
    if let Some(p) = std::env::var("PORT").ok().and_then(|p| p.parse().ok()) {
        m.set_port(&id, p).await?;
    }
    let deep = std::env::var_os("POUSSE").is_some();
    if deep {
        m.set_deep(&id, true).await?;
        check("Wi-Fi refusé en isolation poussée", m.set_network(&id, NetworkMode::Lan).await.is_err());
        m.set_network(&id, NetworkMode::P2p).await?;
    }
    let t = Instant::now();
    let up = run(&m, &id).await?;
    if up {
        let port = m.cfg(&id)?.port;
        check("le jeu répond par la porte de l'appli", tokio::task::spawn_blocking(move || status(port)).await.unwrap().inspect(|s| if !s.contains("version") { println!("   réponse {s:?}") }).is_some_and(|s| s.contains("version")));
        check("le port du jeu n'est pas celui affiché", !deep || lc_gestion::system::open_ports(m.pids()[0].1).iter().all(|p| p.port != port));
    }
    check(&format!("démarre ({:.1} s)", t.elapsed().as_secs_f32()), up);
    if !up {
        m.lines(&id, 0).iter().rev().take(25).rev().for_each(|l| println!("   | {}", l.text));
    }
    if up && std::env::var_os("JOINDRE").is_some() {
        m.set_network(&id, NetworkMode::P2p).await?;
        let p = lc_gestion::p2p::P2p::new(root.join("données"), lc_coeur::net::Net::public());
        p.sync(&m);
        let mut link = String::new();
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let s = p.share(&id, "essai")?;
            if s.online { link = s.link; break; }
        }
        check("serveur visible en P2P", !link.is_empty());
        tokio::time::sleep(Duration::from_secs(3)).await;
        let g = lc_coeur::guest::Guest::new(lc_coeur::net::Net::public(), zeroize::Zeroizing::new([7; 32]));
        let joined = g.join(lc_coeur::code::Invite::parse(&link).unwrap(), None, 0).await;
        check("un joueur rejoint en P2P", joined.is_ok());
        let mut v = g.subscribe();
        let seen = tokio::time::timeout(Duration::from_secs(20), v.wait_for(|v| matches!(v.minecraft, lc_coeur::guest::Minecraft::Up { .. }))).await.is_ok();
        check("le joueur voit Minecraft à travers le P2P", seen);
        g.leave().await;
        p.stop_all().await;
    }
    if up && std::env::var_os("HYBRIDE").is_some() {
        m.stop(&id).await?;
        let offers = m.hybrid_offers(&id).await?;
        let key = offers.iter().flatten().next().map(|o| o.key.clone()).unwrap_or_default();
        println!("   hybride {key}");
        let ok = m.test_hybrid(&id, &key).await?;
        check("hybride testé sur une copie", ok);
        if ok { m.enable_hybrid(&id, &key).await?; }
        check("démarre en hybride", ok && run(&m, &id).await?);
        if !ok { m.lines(&id, 0).iter().rev().take(25).rev().for_each(|l| println!("   | {}", l.text)); }
    }
    if a.get(4).is_some() && up {
        full(&m, &id, &root).await?;
    }
    let t = Instant::now();
    m.stop(&id).await?;
    check(&format!("arrêt propre ({:.1} s)", t.elapsed().as_secs_f32()), wait(&m, &id, Status::Stopped, 5).await);
    m.save().await?;
    let again = Manager::load(paths())?;
    check("relu à l'identique", again.cfg(&id)? == m.cfg(&id)?);
    Ok(())
}

fn status(port: u16) -> Option<String> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    s.write_all(&[15, 0, 0, 9, b'l', b'o', b'c', b'a', b'l', b'h', b'o', b's', b't', 0x63, 0xdd, 1, 1, 0]).ok()?;
    let mut b = [0; 4096];
    let n = s.read(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b[..n]).into_owned())
}

async fn full(m: &Manager, id: &str, root: &std::path::Path) -> Result<()> {
    let dir = m.cfg(id)?.dir;
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
    check("port fermé depuis le réseau", lc_gestion::system::open_ports(m.pids()[0].1).iter().filter(|p| p.port == m.cfg(id).unwrap().port).all(|p| p.address.is_loopback()));
    m.command(id, "say é à 日本")?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    check("accents dans la console", said(m, id, "é à 日本"));
    check("deuxième lancement ignoré", matches!(m.start(id, false).await?, Started::Yes));
    let t = Instant::now();
    let b = m.backup(id, "essai", false).await?;
    check(&format!("backup serveur allumé ({:.1} s, {} fichiers)", t.elapsed().as_secs_f32(), b.file_count), b.hot && m.verify(id, &b.id).await? == b.file_count);
    check("le serveur tourne toujours", m.view(id)?.status == Status::Running && !m.view(id)?.busy);
    m.player(id, Act::Allow, "Notch", "").await?;
    check("whitelist en marche", m.players(id)?.allowed == ["Notch"]);
    m.player(id, Act::Op, "Notch", "").await?;
    m.set_fields(id, vec![("max-players".into(), "7".into()), ("motd".into(), "§6Été ✨".into())]).await?;
    check("réglages écrits serveur allumé", read("server.properties").contains("max-players=7"));
    check("réglage interdit refusé", m.set_fields(id, vec![("online-mode".into(), "false".into())]).await.is_err());
    check("mod refusé serveur allumé", m.set_xray(id, 1).await.is_err());
    m.stop(id).await?;

    std::fs::write(dir.join("server.properties"), read("server.properties").replace("online-mode=true", "online-mode=false").replace("server-ip=127.0.0.1", "server-ip="))?;
    std::fs::write(dir.join("plugins/intrus.jar"), "x")?;
    let e = m.start(id, false).await.err();
    check(&format!("plugin ajouté à la main bloqué ({})", e.as_ref().map_or("?", |e| &e.message)), e.is_some());
    let al = m.cfg(id)?.security_alerts[0].id.clone();
    std::fs::write(dir.join("plugins/intrus.jar"), "y")?;
    m.resolve_alert(id, &al, true).await?;
    check("« c'est moi » ne vaut pas pour un fichier encore changé", m.start(id, false).await.is_err());
    std::fs::remove_file(dir.join("plugins/intrus.jar"))?;
    let jar = std::fs::read(dir.join("server.jar"))?;
    std::fs::write(dir.join("server.jar"), [&jar[..], b"x"].concat())?;
    check("jar principal modifié bloqué", m.start(id, false).await.is_err());
    std::fs::write(dir.join("server.jar"), &jar)?;
    std::fs::write(dir.join("ops.json"), r#"[{"name":"Pirate","level":4}]"#)?;
    check("redémarre une fois remis en état", run(m, id).await?);
    check("sécurité réimposée", read("server.properties").contains("online-mode=true") && read("server.properties").contains("server-ip=127.0.0.1"));
    check("opérateur inconnu signalé", m.cfg(id)?.security_alerts.iter().any(|a| a.message.contains("pirate")));
    m.stop(id).await?;

    m.set_xray(id, 2).await?;
    let ac = m.anticheat(id)?;
    check("anti-xray écrit partout", ac.overworld == Some(2) && ac.nether.is_none_or(|n| n == 2) && !ac.xray_live);
    let want = Protections { afk_minutes: 20, anti_fly: true, secure_chat: true, hide_players: false, item_obfuscation: Some(true), packet_limiter: Some(true), anti_seed: Some(true) };
    m.set_protections(id, want.clone()).await?;
    check("protections relues", m.protections(id)? == want);
    let (hits, n) = lc_gestion::content::search(&m.target(id, None)?, "grimac", 0).await?;
    println!("   recherche : {n} résultats, {}", hits[0].title);
    let grim = "grimac";
    m.install_content(id, grim, None).await?;
    check("double installation refusée", m.install_content(id, grim, None).await.is_err());
    check("démarre avec GrimAC", run(m, id).await? && m.anticheat(id)?.grim_live);
    m.stop(id).await?;
    m.set_grim(id, GrimMode::Kick, 100).await?;
    check("sanction GrimAC relue", m.anticheat(id)?.grim_mode == Some(GrimMode::Kick));
    let f = m.installed(id, None, true).await?[0].file.clone();
    m.toggle_content(id, &f, false, None).await?;
    check("plugin désactivé", !m.installed(id, None, false).await?[0].enabled);
    let (d, ok) = m.deployments(id)?.into_iter().find(|(d, _)| d.summary.contains("Ajout")).unwrap();
    check("ajout annulable", ok);
    m.rollback(id, &d.id).await?;
    check("retour en arrière", m.installed(id, None, false).await?.is_empty() && m.anticheat(id)?.overworld == Some(2));
    std::fs::write(dir.join("world/marque.txt"), "x")?;
    m.restore_parts(id, &b.id, &[Part::World]).await?;
    check("monde seul restauré", !dir.join("world/marque.txt").exists() && read("server.properties").contains("max-players=7"));
    let copy = m.duplicate(id, "Copie").await?;
    check("dupliqué", m.cfg(&copy)?.port != m.cfg(id)?.port);

    let (m2, id2) = (m.clone(), id.to_owned());
    let s = tokio::spawn(async move { m2.start(&id2, false).await.is_ok() });
    tokio::time::sleep(Duration::from_millis(30)).await;
    m.stop(id).await?;
    let _ = s.await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    check("annulé pendant la préparation", m.view(id)?.status == Status::Stopped && m.running() == 0);
    check("redémarre", run(m, id).await?);
    lc_gestion::system::kill(m.pids()[0].1);
    let mut c = m.subscribe();
    let _ = tokio::time::timeout(Duration::from_secs(8), async { while m.view(id).unwrap().status != Status::Crashed { let _ = c.changed().await; } }).await;
    check("plantage vu", m.view(id)?.status == Status::Crashed && said(m, id, "inattendue"));
    check("redémarre après plantage", run(m, id).await?);
    let _ = root;
    Ok(())
}
