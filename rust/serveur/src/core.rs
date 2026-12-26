//! Le moteur : serveurs, partage, mesures, sur ses propres fils. L'interface ne l'attend jamais.
use lc_coeur::net::Net;
use lc_gestion::fs_safe::{read_json, write_json};
use lc_gestion::manager::{Manager, Paths};
use lc_gestion::metrics::Metrics;
use lc_gestion::p2p::P2p;
use lc_gestion::playit::Playit;
use lc_gestion::text::Result;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::Notify;

pub struct Core {
    pub rt: Runtime,
    pub m: Manager,
    pub p2p: P2p,
    pub playit: Playit,
    pub metrics: Metrics,
    /// Windows ou Linux veut fermer la session : arrêt propre demandé.
    pub ending: Arc<Notify>,
    /// Second lancement : la fenêtre passe devant.
    pub opened: Arc<Notify>,
}

/// Mêmes dossiers que la version 1.x : les serveurs, les codes et les réglages sont repris tels quels.
pub fn paths() -> Paths {
    #[cfg(feature = "essai")]
    if let Some(r) = std::env::var_os("LC_SERVEUR_TEST_ROOT").map(std::path::PathBuf::from) {
        return Paths { data: r.join("data"), servers: r.join("serveurs"), backups: r.join("backups") };
    }
    let docs = dirs::document_dir().or_else(|| dirs::home_dir().map(|h| h.join("Documents"))).unwrap_or_else(std::env::temp_dir);
    let data = dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("LocalChunk Serveur");
    Paths { data, servers: docs.join("Serveurs Minecraft"), backups: docs.join("Serveurs Minecraft - Backups") }
}

fn network() -> Net {
    #[cfg(feature = "essai")]
    if let Some(url) = std::env::var("LC_ANNUAIRE").ok().and_then(|u| u.parse().ok()) {
        return Net::local(url);
    }
    Net::public()
}

/// Avant une montée de version : registre, réglages et historiques sont copiés à part.
fn keep_config(m: &Manager) -> Result<()> {
    let (data, root) = (&m.0.paths.data, m.settings().backups_root.join("_application"));
    let (marker, now) = (data.join("app-version.json"), env!("CARGO_PKG_VERSION"));
    let before = read_json::<serde_json::Value>(&marker).ok().flatten().and_then(|v| v["version"].as_str().map(str::to_owned));
    if before.as_deref() == Some(now) {
        return Ok(());
    }
    if let Some(v) = before {
        let label: String = v.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).take(30).collect();
        let to = root.join(format!("config-app-v{label}-{}", chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S")));
        std::fs::create_dir_all(&to)?;
        // Les webhooks Discord contiennent un jeton : ils ne sortent pas du dossier de l'application.
        if let Some(mut list) = read_json::<Vec<serde_json::Value>>(&data.join("servers.json")).ok().flatten() {
            for o in list.iter_mut().filter_map(|s| s.as_object_mut()) {
                o.remove("discord");
            }
            write_json(&to.join("servers.json"), &list)?;
        }
        for f in ["settings.json", "deployments", "anticheat"] {
            copy(&data.join(f), &to.join(f))?;
        }
    }
    write_json(&marker, &serde_json::json!({ "version": now }))
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_file() {
        std::fs::copy(from, to)?;
    } else if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

impl Core {
    pub fn start(p: Paths) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;
        let _in = rt.enter();
        let data = p.data.clone();
        let m = Manager::load(p)?;
        // Une sauvegarde impossible (disque absent) n'empêche pas d'utiliser l'application ; le marqueur reste, elle
        // sera donc refaite au prochain lancement.
        let _ = keep_config(&m);
        let p2p = P2p::new(data.clone(), network());
        p2p.prune(&m);
        let playit = Playit::new(m.clone());
        let metrics = Metrics::start(m.clone());
        let (ending, opened) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        rt.spawn(m.clone().scheduler());
        rt.spawn(playit.clone().run());
        rt.spawn(follow(m.clone(), p2p.clone()));
        rt.spawn(session(ending.clone()));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        rt.spawn(async move { lc_interface::instance::serve("serveur", &data, tx).await });
        let o = opened.clone();
        rt.spawn(async move { while rx.recv().await.is_some() { o.notify_one() } });
        awake(&m);
        drop(_in);
        Ok(Self { rt, m, p2p, playit, metrics, ending, opened })
    }
}

/// Le partage par code suit l'état des serveurs.
async fn follow(m: Manager, p2p: P2p) {
    let mut changed = m.subscribe();
    let mut count = m.list().len();
    loop {
        p2p.sync(&m);
        let n = m.list().len();
        if n < count { p2p.prune(&m); }
        count = n;
        // Toutes les 15 secondes même sans changement : reprise après une coupure d'Internet.
        if let Ok(Err(_)) = tokio::time::timeout(Duration::from_secs(15), changed.changed()).await { return; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Le PC ne se met pas en veille tant qu'un serveur tourne.
fn awake(m: &Manager) {
    let m = m.clone();
    let _ = std::thread::Builder::new().name("veille".into()).spawn(move || {
        let mut on = false;
        #[cfg(unix)]
        let mut lock: Option<std::process::Child> = None;
        loop {
            let want = m.running() > 0;
            if want != on {
                on = want;
                #[cfg(windows)]
                {
                    lc_gestion::windows::keep_awake(on);
                    lc_gestion::windows::hold_session(on);
                }
                #[cfg(unix)]
                {
                    if let Some(mut c) = lock.take() { let _ = c.kill(); let _ = c.wait(); }
                    if on { lock = lc_gestion::system::inhibit(&lc_gestion::text::t("Arrêt propre des serveurs…")); }
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

async fn session(ending: Arc<Notify>) {
    #[cfg(windows)]
    loop {
        lc_gestion::windows::session_end(&lc_gestion::text::t("Arrêt propre des serveurs…")).await;
        ending.notify_one();
    }
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut a), Ok(mut b)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return };
        loop {
            tokio::select! { _ = a.recv() => {}, _ = b.recv() => {} }
            ending.notify_one();
        }
    }
}
