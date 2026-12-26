//! Tous les serveurs de l'utilisateur : registre, création, démarrage, arrêt.
//! L'état tient derrière un seul verrou, jamais gardé pendant une attente.
use crate::backups::{self, Scope, Step, Store};
use crate::deployments::{self, Check, Record};
use crate::fs_safe::{self, folder_name, is_inside, join_rel, random_hex, remove_dir, write_atomic};
use crate::java::Java;
use crate::model::*;
use crate::process::{Event, Exit, Proc, State, Stream};
use crate::props::{self, Properties};
use crate::system::{self, OpenPort, RESERVED_RAM_MB, RUNTIME_DIR};
use crate::text::{Error, Result};
use crate::versions::{self, Install};
use crate::{archive, bail, discord, download, err, guard, tr};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};

pub const MIN_RAM_MB: u64 = 1024;
const MAX_LINES: usize = 3000;

pub struct Paths {
    /// Registre, Java, identités.
    pub data: PathBuf,
    pub servers: PathBuf,
    pub backups: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub seq: u64,
    pub text: String,
    pub stream: Stream,
}

#[derive(Default)]
pub struct Console {
    lines: VecDeque<Line>,
    next: u64,
}

impl Console {
    fn push(&mut self, text: String, stream: Stream) {
        self.lines.push_back(Line { seq: self.next, text, stream });
        self.next += 1;
        if self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
    }
}

/// Notification du système (plantage, alerte).
#[derive(Clone, Debug)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub server: Option<String>,
}

pub(crate) struct Server {
    pub cfg: ServerConfig,
    pub status: Status,
    pub proc: Option<Arc<Proc>>,
    pub console: Console,
    pub whitelist: bool,
    /// Une seule opération longue à la fois.
    pub busy: bool,
    /// Démarrage en préparation. true = « Arrêter » demandé entre-temps.
    pub launching: Option<Arc<AtomicBool>>,
    pub orphan: Option<u32>,
    pub started_on_lan: bool,
    pub progress: Option<(String, Option<f32>)>,
    pub ports: Vec<OpenPort>,
    pub suspects: Vec<crate::content::Suspect>,
}

impl Server {
    fn new(cfg: ServerConfig) -> Self {
        let whitelist = whitelist_on(&cfg);
        Self { cfg, status: Status::Stopped, proc: None, console: Console::default(), whitelist, busy: false, launching: None, orphan: None, started_on_lan: false, progress: None, ports: vec![], suspects: vec![] }
    }
    pub fn alive(&self) -> bool {
        self.proc.as_ref().is_some_and(|p| p.alive())
    }
    pub fn ready(&self) -> bool {
        self.proc.as_ref().is_some_and(|p| p.state() == State::Running)
    }
}

pub(crate) fn whitelist_on(cfg: &ServerConfig) -> bool {
    let p = Properties::read(&cfg.dir);
    ["white-list", "enforce-whitelist"].iter().all(|k| p.get(k).is_some_and(|v| v.eq_ignore_ascii_case("true")))
}

/// Ce que l'interface affiche d'un serveur.
#[derive(Clone, Debug)]
pub struct View {
    pub cfg: ServerConfig,
    pub status: Status,
    pub alive: bool,
    pub busy: bool,
    pub whitelist: bool,
    pub players: Vec<String>,
    pub orphan: bool,
    pub progress: Option<(String, Option<f32>)>,
    pub ports: Vec<OpenPort>,
    pub suspects: Vec<crate::content::Suspect>,
    /// Mode réseau changé pendant que le serveur tourne : Some(true) = encore ouvert au réseau local.
    pub network_pending: Option<bool>,
    pub webhook: Option<String>,
}

pub(crate) struct Data {
    pub servers: BTreeMap<String, Server>,
    /// Lignes du registre écrites par une autre version et illisibles ici : gardées telles quelles.
    unreadable: Vec<Value>,
    pub settings: Settings,
}

pub struct Inner {
    pub paths: Paths,
    pub(crate) data: Mutex<Data>,
    save: tokio::sync::Mutex<()>,
    pub java: Java,
    pub backups: Store,
    pub deployments: deployments::Log,
    pub(crate) discord: discord::Notifier,
    changed: watch::Sender<u64>,
    notices: broadcast::Sender<Notice>,
    noticed: Mutex<HashMap<String, Instant>>,
    /// Un compte playit est lié (sinon le mode playit ne démarre pas).
    pub playit_linked: AtomicBool,
}

#[derive(Clone)]
pub struct Manager(pub Arc<Inner>);

pub enum Started {
    Yes,
    /// Avertissement à confirmer (mémoire).
    Confirm(String),
}

pub struct NewServer {
    pub name: String,
    pub kind: ServerType,
    pub mc: String,
    pub loader: Option<String>,
    pub ram_mb: u64,
    pub eula: bool,
    pub webhook: Option<String>,
}

pub fn server_name(n: &str) -> Result<String> {
    let n = n.trim();
    if !(1..=40).contains(&n.chars().count()) {
        bail!("Le nom doit faire entre 1 et 40 caractères."; "Choisis un nom plus court.");
    }
    if n.chars().any(|c| c.is_control() || "<>:\"/\\|?*\u{2028}\u{2029}".contains(c)) {
        bail!("Le nom contient un caractère interdit."; "Évite les caractères < > : \" / \\ | ? *.");
    }
    Ok(n.into())
}

pub fn note(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).take(500).collect()
}

pub(crate) fn new_id() -> String {
    let h = random_hex(16);
    format!("{}-{}-4{}-a{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..])
}

/// Opération longue en cours : le serveur est libéré même si la tâche est interrompue.
pub(crate) struct Busy(Arc<Inner>, String);
impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(s) = self.0.lock().servers.get_mut(&self.1) {
            s.busy = false;
            s.progress = None;
        }
        self.0.touch();
    }
}

struct Launching(Arc<Inner>, String);
impl Drop for Launching {
    fn drop(&mut self) {
        if let Some(s) = self.0.lock().servers.get_mut(&self.1) {
            s.launching = None;
            // Préparation abandonnée : aucun processus n'a été lancé.
            if !s.alive() && matches!(s.status, Status::Starting | Status::Stopping) {
                s.status = Status::Stopped;
                s.progress = None;
            }
        }
        self.0.touch();
    }
}

/// Référence d'avant une opération, pour savoir ce qu'elle a réellement changé.
pub(crate) struct FileState {
    target: Option<String>,
    launch: Option<String>,
    deps: Hashes,
    content: Hashes,
    ops: Vec<String>,
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await?
}

impl Inner {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn touch(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }
    pub(crate) fn with<T>(&self, id: &str, f: impl FnOnce(&mut Server) -> T) -> Result<T> {
        match self.lock().servers.get_mut(id) {
            Some(s) => Ok(f(s)),
            None => bail!("Serveur introuvable."; "Il a peut-être été supprimé ; actualise la liste."),
        }
    }
    pub(crate) fn status(&self, id: &str, st: Status) {
        let _ = self.with(id, |s| s.status = st);
        self.touch();
    }
    pub(crate) fn say(&self, id: &str, text: String) {
        let _ = self.with(id, |s| s.console.push(text, Stream::App));
        self.touch();
    }
    pub(crate) fn step(self: &Arc<Self>, id: &str) -> Step {
        let (me, id) = (self.clone(), id.to_owned());
        Arc::new(move |text, ratio| {
            let _ = me.with(&id, |s| s.progress = Some((text, ratio)));
            me.touch();
        })
    }

    pub fn notify(&self, title: String, body: String, server: Option<&str>) {
        if !self.lock().settings.notifications {
            return;
        }
        // Pas plus d'une notification identique par minute.
        let mut n = self.noticed.lock().unwrap_or_else(|e| e.into_inner());
        n.retain(|_, t| t.elapsed() < Duration::from_secs(60));
        if n.insert(format!("{}|{title}", server.unwrap_or("")), Instant::now()).is_none() {
            let _ = self.notices.send(Notice { title, body, server: server.map(str::to_owned) });
        }
    }
}

const SEALED_V1: &str = "enc1:";
const SEALED: &str = "enc2:";

impl Manager {
    /// Relit les données existantes (y compris celles des versions 1.x).
    pub fn load(paths: Paths) -> Result<Self> {
        let settings_file = paths.data.join("settings.json");
        let mut settings: Settings = fs_safe::read_json(&settings_file).ok().flatten().unwrap_or(Settings { backups_root: PathBuf::new(), playit_enabled: false, retention: 10, notifications: true, extra: Map::new() });
        if !settings.backups_root.is_absolute() {
            settings.backups_root = paths.backups.clone();
        }
        settings.retention = if (1..=200).contains(&settings.retention) { settings.retention } else { 10 };
        // Registre illisible : arrêt avec un message. Repartir de zéro ferait disparaître tous les serveurs.
        let raw: Vec<Value> = fs_safe::read_json(&paths.data.join("servers.json")).map_err(|e| err!("La liste des serveurs est illisible."; "{0}", e.hint))?.unwrap_or_default();
        let backups = Store::new(settings.backups_root.clone(), paths.servers.join(".travail"));
        let (mut servers, mut unreadable) = (BTreeMap::new(), vec![]);
        let runtimes = paths.data.join("runtimes");
        let mut reseal = false;
        for v in raw {
            let Ok(mut cfg) = serde_json::from_value::<ServerConfig>(v.clone()) else {
                unreadable.push(v);
                continue;
            };
            if let Some(d) = &mut cfg.discord {
                let open = match d.url.split_at_checked(5) {
                    Some((SEALED, x)) => unhex(x).and_then(|b| lc_coeur::secret::open(&b).ok()),
                    Some((SEALED_V1, x)) => { reseal = true; lc_coeur::secret::open_v1(&paths.data, x) }
                    _ => { reseal = true; Some(zeroize::Zeroizing::new(d.url.clone().into_bytes())) }
                };
                match open.and_then(|b| discord::check(std::str::from_utf8(&b).ok()?).ok()) {
                    Some(u) => d.url = u,
                    // Chiffré par un autre PC ou un autre compte : à recoller.
                    None => cfg.discord = None,
                }
            }
            let mut s = Server::new(cfg);
            if s.cfg.last_backup_at.is_none() {
                s.cfg.last_backup_at = backups.list(&s.cfg.id).ok().and_then(|l| l.into_iter().find(|b| b.scope == Scope::Full)).map(|b| b.created_at);
            }
            let pid = std::fs::read_to_string(s.cfg.dir.join(RUNTIME_DIR).join("pid")).ok().and_then(|p| p.trim().parse().ok());
            s.orphan = pid.filter(|p| system::is_our_java(*p, &s.cfg.dir, &runtimes));
            servers.insert(s.cfg.id.clone(), s);
        }
        let _ = remove_dir(&paths.servers.join(".travail"));
        let me = Self(Arc::new(Inner {
            java: Java::new(runtimes),
            backups,
            deployments: deployments::Log::new(paths.data.join("deployments")),
            discord: discord::Notifier::new(),
            data: Mutex::new(Data { servers, unreadable, settings }),
            save: Default::default(),
            changed: watch::Sender::new(0),
            notices: broadcast::channel(32).0,
            noticed: Default::default(),
            playit_linked: AtomicBool::new(false),
            paths,
        }));
        if reseal {
            let m = me.clone();
            tokio::spawn(async move { m.save().await });
        }
        Ok(me)
    }

    pub(crate) fn insert(&self, cfg: ServerConfig) {
        self.0.lock().servers.insert(cfg.id.clone(), Server::new(cfg));
        self.0.touch();
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }
    pub fn notices(&self) -> broadcast::Receiver<Notice> {
        self.0.notices.subscribe()
    }
    pub fn settings(&self) -> Settings {
        self.0.lock().settings.clone()
    }

    /// Une seule écriture à la fois, toujours avec l'état le plus récent.
    pub async fn save(&self) -> Result<()> {
        let _one = self.0.save.lock().await;
        let list: Vec<Value> = {
            let d = self.0.lock();
            let one = |s: &Server| {
                let mut c = s.cfg.clone();
                // Le webhook contient un jeton : chiffré, ou absent si le chiffrement est indisponible.
                c.discord = c.discord.and_then(|w| Some(Discord { url: format!("{SEALED}{}", lc_coeur::code::hex(&lc_coeur::secret::seal(w.url.as_bytes()).ok()?)), ..w }));
                serde_json::to_value(c).ok()
            };
            d.servers.values().filter_map(one).chain(d.unreadable.iter().cloned()).collect()
        };
        let file = self.0.paths.data.join("servers.json");
        blocking(move || fs_safe::write_json(&file, &list)).await
    }

    pub(crate) async fn save_settings(&self) -> Result<()> {
        let (file, s) = (self.0.paths.data.join("settings.json"), self.settings());
        blocking(move || fs_safe::write_json(&file, &s)).await?;
        self.0.touch();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Lecture
    // -----------------------------------------------------------------------
    pub fn list(&self) -> Vec<View> {
        let mut v: Vec<View> = self.0.lock().servers.values().map(view).collect();
        v.sort_by(|a, b| a.cfg.created_at.cmp(&b.cfg.created_at));
        v
    }
    pub fn view(&self, id: &str) -> Result<View> {
        self.0.with(id, |s| view(s))
    }
    pub fn cfg(&self, id: &str) -> Result<ServerConfig> {
        self.0.with(id, |s| s.cfg.clone())
    }
    /// Lignes de console à partir de `from`.
    pub fn lines(&self, id: &str, from: u64) -> Vec<Line> {
        self.0.with(id, |s| s.console.lines.iter().filter(|l| l.seq >= from).cloned().collect()).unwrap_or_default()
    }
    pub fn running(&self) -> usize {
        self.0.lock().servers.values().filter(|s| s.alive()).count()
    }
    pub fn busy(&self) -> usize {
        self.0.lock().servers.values().filter(|s| s.busy).count()
    }
    pub fn pids(&self) -> Vec<(String, u32)> {
        self.0.lock().servers.iter().filter(|(_, s)| s.alive()).filter_map(|(id, s)| Some((id.clone(), s.proc.as_ref()?.pid?))).collect()
    }
    /// Serveur prêt à accueillir des joueurs par code, même pendant un backup à chaud.
    pub fn wants_p2p(&self, id: &str) -> bool {
        self.0.with(id, |s| s.cfg.network == NetworkMode::P2p && s.ready()).unwrap_or(false)
    }

    pub(crate) fn exclusive(&self, id: &str) -> Result<Busy> {
        self.0.with(id, |s| {
            if s.busy || s.launching.is_some() {
                bail!("Une opération est déjà en cours sur ce serveur."; "Attends qu'elle se termine.");
            }
            s.busy = true;
            Ok(())
        })??;
        Ok(Busy(self.0.clone(), id.into()))
    }

    pub(crate) fn must_be_stopped(&self, id: &str, message: String) -> Result<()> {
        if self.0.with(id, |s| s.alive() || s.launching.is_some())? { Err(Error::new(message, tr!("Clique sur Arrêter, puis recommence."))) } else { Ok(()) }
    }

    // -----------------------------------------------------------------------
    // Création
    // -----------------------------------------------------------------------
    pub fn ram_limits() -> (u64, u64) {
        (MIN_RAM_MB, system::total_ram_mb().saturating_sub(RESERVED_RAM_MB).max(MIN_RAM_MB))
    }

    pub(crate) fn check_ram(mb: u64) -> Result<u64> {
        let (min, max) = Self::ram_limits();
        if !(min..=max).contains(&mb) {
            bail!("La RAM doit être comprise entre {0} et {1} Go.", min / 1024, max / 1024; "Il faut garder au moins {0} Go pour Windows.", RESERVED_RAM_MB / 1024);
        }
        Ok(mb)
    }

    pub async fn create(&self, n: NewServer) -> Result<String> {
        let name = server_name(&n.name)?;
        let ram_mb = Self::check_ram(n.ram_mb)?;
        if !n.eula {
            bail!("Tu dois accepter l'EULA de Minecraft pour créer un serveur."; "Lis l'EULA (lien dans l'assistant) et coche la case si tu l'acceptes.");
        }
        let webhook = n.webhook.filter(|w| !w.trim().is_empty()).map(|w| discord::check(&w)).transpose()?;
        if webhook.is_some() && lc_coeur::secret::seal(b"essai").is_err() {
            bail!("Stockage sécurisé indisponible : webhook non enregistré."; "Réessaie.");
        }
        let plan = versions::resolve(n.kind, &n.mc, n.loader.as_deref()).await?;
        let id = new_id();
        let dir = self.0.paths.servers.join(format!("{}-{}", folder_name(&name), &id[..8]));
        let taken: Vec<u16> = self.0.lock().servers.values().map(|s| s.cfg.port).collect();
        let now = now_iso();
        let cfg = ServerConfig {
            id: id.clone(), name, kind: n.kind, mc_version: plan.mc.clone(), loader_version: plan.loader.clone(), java_major: plan.java, ram_mb, port: system::free_port(&taken)?, dir: dir.clone(),
            network: NetworkMode::Lan, firewall: None, eula_accepted_at: Some(now.clone()), created_at: now, launch: None, last_ready_at: None, last_plugins: vec![], schedule: vec![], hybrid: None,
            launch_sha256: None, libs_sha256: None, launch_deps: None, content_snapshot: None, disabled_refs: None, known_ops: None, pending_whitelist: vec![], last_backup_at: None, security_alerts: vec![],
            discord: webhook.map(|url| Discord { url, players: true, status: true }), extra: Map::new(),
        };
        let mut s = Server::new(cfg.clone());
        s.status = Status::Installing;
        self.0.lock().servers.insert(id.clone(), s);
        self.0.touch();
        let done = async {
            let _busy = self.exclusive(&id)?;
            self.save().await?;
            self.install(&id, &plan).await?;
            self.first_files(&cfg).await?;
            self.refresh_references(&id).await
        }
        .await;
        if let Err(e) = done {
            // Installation ratée : rien ne reste, ni dans la liste ni sur le disque.
            self.0.lock().servers.remove(&id);
            let _ = blocking(move || remove_dir(&dir)).await;
            let _ = self.save().await;
            self.0.touch();
            return Err(e);
        }
        self.0.with(&id, |s| s.whitelist = true)?;
        self.0.say(&id, tr!("Installation terminée. Tu peux démarrer le serveur."));
        // Premier point de retour : son échec (disque de backup absent) n'empêche pas de jouer.
        if let Err(e) = self.creation_point(&id).await {
            self.0.say(&id, format!("{} {}", e.message, e.hint));
        }
        self.0.status(&id, Status::Stopped);
        Ok(id)
    }

    async fn creation_point(&self, id: &str) -> Result<()> {
        let _busy = self.exclusive(id)?;
        let cfg = self.cfg(id)?;
        let loader = cfg.loader_version.as_ref().map(|l| format!(" / {l}")).unwrap_or_default();
        let mut r = Record::new(deployments::Kind::Creation, &tr!("Création ({0} {1}{2}, Java {3})", cfg.kind.label(), cfg.mc_version, loader, cfg.java_major), Scope::Full);
        let req = backups::Request { kind: backups::Kind::Deployment, label: tr!("Création du serveur"), note: String::new(), scope: Scope::Full };
        let m = self.0.backups.create(&cfg, req, None, self.0.step(id)).await?;
        self.0.with(id, |s| s.cfg.last_backup_at = Some(m.created_at.clone()))?;
        (r.after, r.size_bytes) = (Some(m.id), m.size_bytes);
        self.0.deployments.add(id, r)?;
        self.save().await
    }

    /// Java, puis les fichiers du serveur. Sert à la création et au changement de version.
    pub(crate) async fn install(&self, id: &str, plan: &Install) -> Result<()> {
        let cfg = self.cfg(id)?;
        for w in &plan.warnings {
            self.0.say(id, tr!("Avertissement : {0}", w));
        }
        let java = self.java(id, plan.java).await?;
        let step = self.0.step(id);
        // Quatre téléchargements à la fois ; chaque fichier est vérifié avant d'exister sous son vrai nom.
        let one = |a: versions::Artifact| {
            let (step, dir) = (step.clone(), cfg.dir.clone());
            async move {
                let short = a.file.rsplit('/').next().unwrap_or("").to_owned();
                let label = tr!("Téléchargement de {0}", short);
                let sha = download::file(&a.url, &join_rel(&dir, &a.file), &a.hash, a.size, &|r| step(label.clone(), r)).await?;
                let how = if a.hash.strong() { tr!("empreinte {0} vérifiée", a.hash.label()) } else { tr!("empreinte {0} vérifiée (vérification faible)", a.hash.label()) };
                self.0.say(id, tr!("Téléchargé : {0} — {1} (SHA-256 : {2}).", a.file, how, sha));
                Ok::<_, Error>(())
            }
        };
        use futures_util::{StreamExt, TryStreamExt};
        futures_util::stream::iter(plan.artifacts.clone()).map(one).buffer_unordered(4).try_collect::<Vec<()>>().await?;

        let launch = if plan.installer {
            self.run_installer(&cfg, plan, &java).await?
        } else if let Some(f) = &plan.fabric {
            let sep = if cfg!(windows) { ";" } else { ":" };
            let mut l = f.jvm.clone();
            l.extend(["-Dfabric.gameJarPath=server.jar".into(), "-cp".into(), f.classpath.join(sep), "net.fabricmc.loader.impl.launch.knot.KnotServer".into()]);
            let file = "localchunk-fabric-args.txt";
            write_atomic(&cfg.dir.join(file), format!("{}\n", l.join("\n")).as_bytes())?;
            let _ = std::fs::remove_file(cfg.dir.join("fabric-server-launch.jar"));
            LaunchSpec::Argsfile { args_file: file.into() }
        } else {
            LaunchSpec::Jar { jar: plan.artifacts[0].file.clone() }
        };
        self.0.with(id, |s| s.cfg.launch = Some(launch))?;
        self.refresh_launch(id).await
    }

    pub(crate) async fn java(&self, id: &str, major: u32) -> Result<PathBuf> {
        let (step, me) = (self.0.step(id), self.0.clone());
        let tampered = move || me.notify(tr!("Java réinstallé par sécurité"), tr!("Les fichiers de Java {0} avaient été modifiés depuis leur installation. Une copie officielle vérifiée a été réinstallée.", major), None);
        self.0.java.ensure(major, &|t, r| step(t, r), &tampered).await
    }

    /// Installeur officiel de Forge ou NeoForge. Deux essais : il garde les bibliothèques déjà reçues.
    async fn run_installer(&self, cfg: &ServerConfig, plan: &Install, java: &std::path::Path) -> Result<LaunchSpec> {
        let jar = &plan.artifacts[0].file;
        self.prefetch_server(cfg, jar).await?;
        self.0.step(&cfg.id)(tr!("Exécution de l'installeur officiel"), None);
        let mut ok = false;
        for attempt in 0..2 {
            if attempt > 0 {
                self.0.say(&cfg.id, tr!("L'installeur a échoué (souvent une coupure réseau) : nouvel essai…"));
            }
            let (_p, mut rx) = Proc::start(java, &["-jar".into(), jar.clone(), "--installServer".into()], &cfg.dir)?;
            while let Some(e) = rx.recv().await {
                match e {
                    Event::Line(t, st) => { let _ = self.0.with(&cfg.id, |s| s.console.push(t, st)); self.0.touch(); }
                    Event::Exit(x) => { ok = x.code == Some(0); break; }
                    _ => {}
                }
            }
            if ok {
                break;
            }
        }
        if !ok {
            bail!("L'installeur officiel a échoué."; "Regarde la console pour le détail ; vérifie ta connexion Internet puis recrée le serveur.");
        }
        let _ = std::fs::remove_file(cfg.dir.join(jar));
        let loader = plan.loader.as_deref().unwrap_or("");
        let args = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };
        let f = if plan.kind == ServerType::Forge { format!("libraries/net/minecraftforge/forge/{}-{loader}/{args}", plan.mc) } else { format!("libraries/net/neoforged/neoforge/{loader}/{args}") };
        if join_rel(&cfg.dir, &f).is_file() {
            return Ok(LaunchSpec::Argsfile { args_file: f });
        }
        // Certaines versions de Forge produisent un jar exécutable à la racine.
        let names: Vec<String> = std::fs::read_dir(&cfg.dir)?.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.ends_with(".jar") && !n.contains("installer")).collect();
        let pick = names.iter().find(|n| n.starts_with("forge-") && n.ends_with("-shim.jar")).or_else(|| names.iter().find(|n| n.starts_with("forge-") || n.starts_with("neoforge-")));
        match pick {
            Some(j) => Ok(LaunchSpec::Jar { jar: j.clone() }),
            None => bail!("Impossible de trouver comment lancer ce serveur après l'installation."; "Cette version du loader n'est peut-être pas encore prise en charge ; essaie une autre version."),
        }
    }

    /// L'installeur télécharge le serveur Mojang avec un délai trop court : il est posé d'avance, vérifié, là où il le cherche.
    async fn prefetch_server(&self, cfg: &ServerConfig, installer: &str) -> Result<()> {
        let zip = cfg.dir.join(installer);
        let text = blocking(move || archive::read_text(&zip, "install_profile.json", 5 << 20)).await.ok().flatten();
        let Some(p) = text.and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| Some(v["serverJarPath"].as_str()?.to_owned())) else { return Ok(()) };
        let rel = p.replace("{LIBRARY_DIR}", "libraries").replace("{MINECRAFT_VERSION}", &cfg.mc_version);
        if !rel.starts_with("libraries/") || !rel.ends_with(".jar") || archive::check_name(&rel).is_err() {
            return Ok(());
        }
        let a = versions::mojang_server(&cfg.mc_version).await?;
        let step = self.0.step(&cfg.id);
        download::file(&a.url, &join_rel(&cfg.dir, &rel), &a.hash, a.size, &|r| step(tr!("Téléchargement du serveur Mojang"), r)).await.map(drop)
    }

    async fn first_files(&self, cfg: &ServerConfig) -> Result<()> {
        let c = cfg.clone();
        blocking(move || {
            write_atomic(&c.dir.join("eula.txt"), format!("# EULA acceptée dans l'application le {}\n# https://aka.ms/MinecraftEULA\neula=true\n", c.eula_accepted_at.as_deref().unwrap_or("")).as_bytes())?;
            let mut v = props::creation_defaults(&c.name);
            v.extend(props::secure_defaults(c.port, c.network));
            props::apply(&c.dir, &v)?;
            // Personne n'est opérateur par défaut.
            for f in ["ops.json", "whitelist.json"] {
                write_atomic(&c.dir.join(f), b"[]\n")?;
            }
            Ok(())
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Démarrage et arrêt
    // -----------------------------------------------------------------------
    pub async fn start(&self, id: &str, force: bool) -> Result<Started> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let go = self.0.with(id, |s| {
            if s.alive() || s.launching.is_some() {
                return Ok(false); // double clic : un seul lancement
            }
            if s.busy {
                bail!("Une opération est en cours sur ce serveur."; "Attends qu'elle se termine.");
            }
            s.launching = Some(cancelled.clone());
            Ok(true)
        })??;
        if !go {
            return Ok(Started::Yes);
        }
        let _launching = Launching(self.0.clone(), id.into());
        self.launch(id, force, &cancelled).await
    }

    async fn launch(&self, id: &str, force: bool, cancelled: &AtomicBool) -> Result<Started> {
        let cfg = self.cfg(id)?;
        if cfg.eula_accepted_at.is_none() {
            bail!("L'EULA n'a pas été acceptée."; "Accepte l'EULA dans les réglages du serveur.");
        }
        let Some(launch) = cfg.launch.clone() else { bail!("Ce serveur n'est pas complètement installé."; "Supprime-le et recrée-le.") };
        if let Some(pid) = self.0.with(id, |s| s.orphan)? {
            if system::is_our_java(pid, &cfg.dir, self.0.java.runtimes()) {
                bail!("Ce serveur tourne encore en arrière-plan (lancé avant un plantage de l'application)."; "Utilise « Forcer l'arrêt » sur ce serveur, ou redémarre ton PC.");
            }
            self.0.with(id, |s| s.orphan = None)?;
        }
        let used: u64 = self.0.lock().servers.values().filter(|s| s.alive()).map(|s| s.cfg.ram_mb).sum::<u64>() + cfg.ram_mb;
        let budget = system::total_ram_mb().saturating_sub(RESERVED_RAM_MB);
        if !force && used > budget {
            let go = |mb: u64| format!("{:.1}", mb as f64 / 1024.0);
            return Ok(Started::Confirm(tr!("Avec ce serveur, {0} Go de RAM seraient réservés aux serveurs, alors qu'il faut garder {1} Go pour Windows (maximum conseillé : {2} Go). Ton PC risque de ralentir fortement. Démarrer quand même ?", go(used), RESERVED_RAM_MB / 1024, go(budget))));
        }
        if !system::port_free(cfg.port) {
            bail!("Le port {0} est déjà utilisé par un autre programme.", cfg.port; "Ferme le programme qui l'utilise, ou change le port du serveur dans ses réglages.");
        }
        let c = cfg.clone();
        let whitelist = blocking(move || Ok(whitelist_on(&c))).await?;
        self.0.with(id, |s| s.whitelist = whitelist)?;
        if cfg.network == NetworkMode::Playit {
            if !self.settings().playit_enabled {
                bail!("playit.gg est désactivé dans les Paramètres."; "Active playit dans les Paramètres, ou choisis un autre mode de connexion pour ce serveur.");
            }
            if !self.0.playit_linked.load(SeqCst) {
                bail!("Aucun compte playit n'est lié."; "Lie ton compte dans Paramètres › playit.gg, ou choisis un autre mode de connexion.");
            }
            if !whitelist {
                bail!("La whitelist est désactivée : le tunnel playit ne sera pas ouvert."; "Réactive la whitelist dans l'onglet Aperçu avant de démarrer en mode playit.");
            }
        }
        self.0.status(id, Status::Starting);
        // Réglages de sécurité imposés à chaque démarrage, même si quelqu'un a modifié le fichier.
        let (dir, mut values) = (cfg.dir.clone(), props::secure_defaults(cfg.port, cfg.network));
        if cfg!(unix) && cfg.network == NetworkMode::Lan {
            // Pas de règle de pare-feu posée sous Linux : seule la carte du réseau local écoute, avec la whitelist.
            let Some(ip) = system::private_ips().into_iter().next() else { bail!("Aucune adresse IPv4 privée disponible pour le réseau local."; "Vérifie ta connexion Internet.") };
            if !whitelist { bail!("La liste blanche doit être activée pour le réseau local sous Linux."; "") }
            values.retain(|v| v.0 != "server-ip");
            values.push(("server-ip", ip));
        }
        let hybrid = cfg.hybrid.clone();
        blocking(move || {
            props::apply(&dir, &values)?;
            if hybrid.is_some_and(|h| h.kind == HybridKind::Youer) { crate::hybrid::harden_youer(&dir)?; }
            Ok(())
        })
        .await?;
        let java = self.java(id, cfg.java_major).await?;
        if cfg.network == NetworkMode::Lan {
            self.firewall(&cfg, &java).await?;
        }
        let rel = launch.file();
        if archive::check_name(rel).is_err() || !rel.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-/+".contains(&b)) || !is_inside(&cfg.dir, &join_rel(&cfg.dir, rel)) {
            bail!("Configuration de lancement invalide."; "Recrée le serveur.");
        }
        if !join_rel(&cfg.dir, rel).is_file() {
            bail!("Le fichier de lancement du serveur est introuvable."; "Restaure un backup ou recrée le serveur.");
        }
        self.integrity(id, &launch).await?;
        let (c, l, protect) = (cfg.clone(), launch.clone(), self.0.paths.data.join("protection"));
        let args = blocking(move || {
            if c.kind.plugins() || c.hybrid.is_some() {
                guard::drop_remapped(&c.dir)?;
            }
            let mut a: Vec<String> = vec![format!("-Xms{}M", c.ram_mb.min(1024)), format!("-Xmx{}M", c.ram_mb)];
            a.extend(["-XX:+UseG1GC", "-XX:+ParallelRefProcEnabled", "-XX:MaxGCPauseMillis=200", "-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8", "-Dstdin.encoding=UTF-8"].map(str::to_owned));
            a.extend(guard::jvm_args(c.kind, &c.mc_version, &protect)?);
            match &l {
                LaunchSpec::Jar { jar } => a.extend(["-jar".into(), jar.clone()]),
                LaunchSpec::Argsfile { args_file } => a.extend(guard::args_file(args_file, c.java_major, &c.dir)?),
            }
            a.push("nogui".into());
            Ok(a)
        })
        .await?;
        // Dernier instant où « Arrêter » évite le lancement : décidé sous le même verrou que l'enregistrement du processus.
        let (proc, events) = {
            let mut d = self.0.lock();
            let Some(s) = d.servers.get_mut(id) else { bail!("Serveur introuvable."; "Il a peut-être été supprimé ; actualise la liste.") };
            if cancelled.load(SeqCst) {
                return Ok(Started::Yes);
            }
            let (p, rx) = Proc::start(&java, &args, &cfg.dir).map_err(|e| Error::technical(tr!("Impossible de lancer Java : {0}", e)))?;
            s.console.lines.clear();
            s.suspects.clear();
            s.started_on_lan = cfg.network == NetworkMode::Lan;
            let mode = match cfg.network {
                NetworkMode::Localhost => tr!("accessible uniquement depuis ce PC"),
                NetworkMode::Lan => tr!("accessible depuis ton Wi-Fi"),
                NetworkMode::P2p => tr!("LocalChunk P2P (code)"),
                NetworkMode::Playit => "playit.gg".into(),
            };
            s.console.push(tr!("Démarrage avec Java {0}, {1} Go de RAM, port {2} ({3}).", cfg.java_major, cfg.ram_mb / 1024, cfg.port, mode), Stream::App);
            s.proc = Some(p.clone());
            s.progress = Some((tr!("Lancement du serveur"), None));
            (p, rx)
        };
        if let Some(pid) = proc.pid {
            let _ = write_atomic(&cfg.dir.join(RUNTIME_DIR).join("pid"), pid.to_string().as_bytes());
        }
        self.0.touch();
        tokio::spawn(self.clone().follow(id.into(), proc, events));
        Ok(Started::Yes)
    }

    async fn firewall(&self, cfg: &ServerConfig, java: &std::path::Path) -> Result<()> {
        if !cfg!(windows) {
            return Ok(());
        }
        let exe = java.to_string_lossy().into_owned();
        let known = cfg.firewall.as_ref().is_some_and(|f| f.scope_version == 2 && f.port == cfg.port && f.java_exe == exe);
        if known && system::rule_exists(&cfg.id).await {
            return Ok(());
        }
        self.0.step(&cfg.id)(tr!("Autorisation du pare-feu Windows : accepte la fenêtre « administrateur » qui s'ouvre"), None);
        self.0.say(&cfg.id, tr!("Création d'une règle de pare-feu : Java, port TCP {0}, réseaux privés uniquement. Windows va demander ton accord.", cfg.port));
        system::allow_in_firewall(&cfg.id, cfg.port, java, self.0.java.runtimes()).await?;
        self.0.with(&cfg.id, |s| s.cfg.firewall = Some(Firewall { port: cfg.port, java_exe: exe, scope_version: 2 }))?;
        self.save().await
    }

    /// Suit un processus de son lancement à sa fin.
    async fn follow(self, id: String, proc: Arc<Proc>, mut events: tokio::sync::mpsc::UnboundedReceiver<Event>) {
        let pending = self.0.deployments.list(&id).into_iter().find(|d| d.start_check == Check::Pending);
        let (mut ready, mut plugins) = (false, BTreeSet::new());
        let mut scan = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(20), Duration::from_secs(60));
        let post = |text: String, color: u32, footer: String, players: bool| {
            if let Ok(Some(d)) = self.0.with(&id, |s| s.cfg.discord.clone())
                && if players { d.players } else { d.status }
            {
                self.0.discord.post(&d.url, &text, color, &footer);
            }
        };
        let title = |c: &ServerConfig| format!("{} {}", c.kind.label(), c.mc_version);
        loop {
            let e = tokio::select! {
                e = events.recv() => match e { Some(e) => e, None => return },
                _ = scan.tick(), if ready => { self.watch(&id, &proc).await; continue; }
            };
            match e {
                Event::Line(text, stream) => {
                    if !ready {
                        if let Some(p) = enabled_plugin(&text) { plugins.insert(p); }
                        if let Some(st) = startup_step(&text) { let _ = self.0.with(&id, |s| s.progress = Some(st)); }
                    }
                    if let Some(a) = crate::anticheat::parse_alert(&text) { self.record_grim(&id, a); }
                    let _ = self.0.with(&id, |s| s.console.push(text, stream));
                    self.0.touch();
                }
                Event::Ready => {
                    ready = true;
                    let late = self.0.with(&id, |s| {
                        s.cfg.last_ready_at = Some(now_iso());
                        s.cfg.last_plugins = plugins.iter().cloned().collect();
                        if !s.busy { s.status = Status::Running; s.progress = None; }
                        std::mem::take(&mut s.cfg.pending_whitelist)
                    }).unwrap_or_default();
                    // Joueurs ajoutés à la whitelist pendant que le serveur était éteint.
                    for p in &late { let _ = proc.send(&format!("whitelist add {p}")); }
                    if !late.is_empty() { self.0.say(&id, tr!("Ajoutés à la whitelist : {0}.", late.join(", "))); }
                    let _ = self.save().await;
                    if let Some(d) = &pending { let _ = self.0.deployments.update(&id, |r| if r.id == d.id { r.start_check = Check::Ok }); }
                    if let Ok(c) = self.cfg(&id) { post(tr!("✅ **{0}** est en ligne", discord::escape(&c.name)), 0x6f_b3a0, title(&c), false); }
                    self.0.touch();
                }
                Event::Joined(p) | Event::Left(p) if { self.0.touch(); false } => { let _ = p; }
                Event::Joined(p) => if let Ok(c) = self.cfg(&id) { post(tr!("🟢 **{0}** a rejoint le serveur · {1} connecté(s)", discord::escape(&p), proc.players().len()), 0x5b_b450, c.name, true) },
                Event::Left(p) => if let Ok(c) = self.cfg(&id) { post(tr!("🔴 **{0}** a quitté le serveur · {1} connecté(s)", discord::escape(&p), proc.players().len()), 0x9c_5a54, c.name, true) },
                Event::Exit(x) => {
                    self.ended(&id, x, ready, pending.as_ref()).await;
                    if let Ok(c) = self.cfg(&id) {
                        let n = discord::escape(&c.name);
                        if x.requested { post(tr!("⏹️ **{0}** est arrêté", n), 0x7a_7f8a, title(&c), false) } else { post(tr!("⚠️ **{0}** s'est arrêté de façon inattendue", n), 0xc9_a13b, title(&c), false) }
                    }
                    return;
                }
            }
        }
    }

    async fn ended(&self, id: &str, x: Exit, ready: bool, pending: Option<&Record>) {
        let Ok(cfg) = self.cfg(id) else { return };
        let _ = std::fs::remove_file(cfg.dir.join(RUNTIME_DIR).join("pid"));
        if x.requested {
            self.0.say(id, tr!("Serveur arrêté."));
        } else {
            let code = x.code.map_or("?".into(), |c| c.to_string());
            self.0.say(id, tr!("Le serveur s'est arrêté de façon inattendue (code {0}). Regarde les dernières lignes ci-dessus pour comprendre pourquoi.", code));
            let logs: Vec<String> = self.lines(id, 0).into_iter().map(|l| l.text).collect();
            let c = cfg.clone();
            let sus = blocking(move || Ok(crate::content::suspects(&logs, &c))).await.unwrap_or_default();
            if !sus.is_empty() {
                let names = sus.iter().map(|s| s.label.as_str()).collect::<Vec<_>>().join(", ");
                let tab = if cfg.kind.plugins() { tr!("Plugins") } else { tr!("Mods") };
                self.0.say(id, tr!("Cause probable du plantage : {0}. Tu peux le désactiver depuis l'onglet {1}.", names, tab));
                let _ = self.0.with(id, |s| s.suspects = sus);
            }
            if let (false, Some(d)) = (ready, pending) {
                let _ = self.0.deployments.update(id, |r| if r.id == d.id { r.start_check = Check::Failed });
                self.0.say(id, tr!("Le serveur ne démarre plus depuis le déploiement « {0} ». Tu peux revenir à l'état d'avant en un clic (onglet Monde › Déploiements).", d.summary));
            }
            self.0.notify(tr!("{0} s'est arrêté de façon inattendue", cfg.name), tr!("Ouvre l'application pour voir la cause probable dans la console."), Some(id));
        }
        let _ = self.0.with(id, |s| {
            s.ports.clear();
            s.progress = None;
            if !s.busy { s.status = if x.requested { Status::Stopped } else { Status::Crashed }; }
        });
        self.0.touch();
    }

    /// Pendant que le serveur tourne : nouveaux opérateurs, et ports ouverts en plus par un plugin ou un mod.
    async fn watch(&self, id: &str, proc: &Proc) {
        let (Some(pid), Ok(cfg)) = (proc.pid, self.cfg(id)) else { return };
        let _ = self.check_ops(id).await;
        let ports = blocking(move || Ok(system::open_ports(pid))).await.unwrap_or_default();
        let ports: Vec<OpenPort> = ports.into_iter().filter(|p| !(p.proto == "TCP" && p.port == cfg.port)).collect();
        if self.0.with(id, |s| std::mem::replace(&mut s.ports, ports.clone()) != ports).unwrap_or(false) {
            let open: BTreeSet<String> = ports.iter().filter(|p| !p.address.is_loopback()).map(|p| format!("{} {}", p.proto, p.port)).collect();
            if !open.is_empty() {
                self.0.say(id, tr!("Ce serveur ouvre aussi : {0} (un plugin ou un mod, par exemple une carte web ou un chat vocal).", open.into_iter().collect::<Vec<_>>().join(", ")));
            }
            self.0.touch();
        }
    }

    pub async fn stop(&self, id: &str) -> Result<()> {
        let proc = self.0.with(id, |s| {
            if let Some(l) = &s.launching { l.store(true, SeqCst); }
            if s.alive() || s.launching.is_some() { s.status = Status::Stopping; }
            s.proc.clone().filter(|p| p.alive())
        })?;
        self.0.touch();
        if let Some(p) = proc {
            p.stop(Duration::from_secs(120), |m| self.0.say(id, m)).await;
        }
        Ok(())
    }

    pub async fn restart(&self, id: &str) -> Result<Started> {
        self.stop(id).await?;
        // Le port n'est libéré par le système qu'un court instant après la fin de Java.
        let port = self.cfg(id)?.port;
        for _ in 0..20 {
            if system::port_free(port) { break; }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        self.start(id, true).await
    }

    pub async fn stop_all(&self) {
        let ids: Vec<String> = self.0.lock().servers.keys().cloned().collect();
        futures_util::future::join_all(ids.iter().map(|id| self.stop(id))).await;
    }

    pub fn kill_orphan(&self, id: &str) -> Result<()> {
        let (pid, dir) = self.0.with(id, |s| (s.orphan, s.cfg.dir.clone()))?;
        let Some(pid) = pid else { return Ok(()) };
        if system::is_our_java(pid, &dir, self.0.java.runtimes()) && !system::kill(pid) {
            bail!("Impossible d'arrêter ce processus."; "Redémarre ton PC pour l'arrêter.");
        }
        let _ = std::fs::remove_file(dir.join(RUNTIME_DIR).join("pid"));
        self.0.with(id, |s| s.orphan = None)?;
        self.0.touch();
        Ok(())
    }

    pub fn command(&self, id: &str, text: &str) -> Result<()> {
        let (proc, net) = self.0.with(id, |s| (s.proc.clone(), s.cfg.network))?;
        let Some(proc) = proc else { bail!("Le serveur est éteint."; "Démarre le serveur pour envoyer des commandes.") };
        let first = text.trim().trim_start_matches('/').split_whitespace().next().unwrap_or("").to_lowercase();
        // Derrière playit et le P2P, tous les joueurs ont la même adresse : un ban-ip bannirait tout le monde.
        if matches!(net, NetworkMode::Playit | NetworkMode::P2p) && matches!(first.as_str(), "ban-ip" | "minecraft:ban-ip") {
            bail!("ban-ip est bloqué en mode playit/P2P : tous les joueurs passent par la même adresse IP, tu bannirais tout le monde."; "Utilise « ban Pseudo » (bannissement du compte), qui fonctionne normalement.");
        }
        proc.send(text)?;
        self.track_op(id, text);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Intégrité
    // -----------------------------------------------------------------------
    pub(crate) async fn refresh_launch(&self, id: &str) -> Result<()> {
        let c = self.cfg(id)?;
        let (sha, deps) = blocking(move || Ok((c.launch.as_ref().and_then(|l| guard::hash_launch(&c.dir, l)), guard::launch_deps(&c.dir, c.launch.as_ref())?))).await?;
        self.0.with(id, |s| (s.cfg.launch_sha256, s.cfg.launch_deps, s.cfg.libs_sha256) = (sha, Some(deps), None))
    }

    /// L'état actuel devient la référence complète : après une installation ou une restauration complète seulement.
    pub(crate) async fn refresh_references(&self, id: &str) -> Result<()> {
        self.refresh_launch(id).await?;
        let dir = self.cfg(id)?.dir;
        let (snap, ops) = blocking(move || Ok((guard::content_snapshot(&dir)?, guard::read_ops(&dir)))).await?;
        self.0.with(id, |s| (s.cfg.content_snapshot, s.cfg.known_ops, s.cfg.disabled_refs) = (Some(snap), Some(ops), None))?;
        self.save().await
    }

    pub(crate) async fn file_state(&self, id: &str, content: bool) -> Result<FileState> {
        let c = self.cfg(id)?;
        blocking(move || {
            Ok(FileState {
                target: c.launch.as_ref().map(|l| l.file().to_owned()),
                launch: c.launch.as_ref().and_then(|l| guard::hash_launch(&c.dir, l)),
                deps: guard::launch_deps(&c.dir, c.launch.as_ref())?,
                content: if content { guard::content_snapshot(&c.dir)? } else { Hashes::new() },
                ops: guard::read_ops(&c.dir),
            })
        })
        .await
    }

    /// Références mises à jour après un changement fait par l'application, SANS valider ce qui avait déjà été modifié
    /// en dehors d'elle. `content` = false : l'opération n'écrit que des configurations, un .jar qui change à ce
    /// moment-là ne vient donc pas de l'application.
    pub(crate) async fn adopt(&self, id: &str, before: FileState, content: bool) -> Result<()> {
        let after = self.file_state(id, content).await?;
        self.0.with(id, |s| {
            let c = &mut s.cfg;
            if before.target == after.target {
                migrate_libs(c, &before.deps);
                let args = matches!(c.launch, Some(LaunchSpec::Argsfile { .. }));
                if before.launch != after.launch && (content || args) { c.launch_sha256 = after.launch; }
                let deps = c.launch_deps.get_or_insert_default();
                if content { *deps = guard::adopt(deps, &before.deps, &after.deps); }
                else { for (f, h) in &after.deps { if !before.deps.contains_key(f) { deps.entry(f.clone()).or_insert_with(|| h.clone()); } } }
            }
            if let (true, Some(r)) = (content, &c.content_snapshot) { c.content_snapshot = Some(guard::adopt(r, &before.content, &after.content)); }
            if let Some(k) = &mut c.known_ops {
                k.retain(|o| after.ops.contains(o));
                k.extend(after.ops.iter().filter(|o| !before.ops.contains(o)).cloned());
            }
        })?;
        self.save().await
    }

    /// Avant chaque démarrage : un fichier du serveur, un mod ou un plugin modifié ou ajouté en dehors de l'application
    /// bloque le lancement. Toutes les anomalies sont signalées, la première donne le message.
    async fn integrity(&self, id: &str, launch: &LaunchSpec) -> Result<()> {
        let (c, l) = (self.cfg(id)?, launch.clone());
        let (sha, deps, snap) = blocking(move || Ok((guard::hash_launch(&c.dir, &l).unwrap_or("absent".into()), guard::launch_deps(&c.dir, Some(&l))?, guard::content_snapshot(&c.dir)?))).await?;
        let mut problems: Vec<(AlertKind, String, Hashes, Error)> = vec![];
        self.0.with(id, |s| {
            let c = &mut s.cfg;
            let (mut main, mut libs) = (Hashes::new(), Hashes::new());
            // Serveur créé avant ce contrôle : l'état actuel sert de référence.
            if *c.launch_sha256.get_or_insert_with(|| sha.clone()) != sha { main.insert(launch.file().into(), sha.clone()); }
            migrate_libs(c, &deps);
            let known = c.launch_deps.get_or_insert_default();
            for (f, h) in &deps {
                if known.get(f) != Some(h) { if guard::is_library(f) { &mut libs } else { &mut main }.insert(f.clone(), h.clone()); }
            }
            if !main.is_empty() {
                problems.push((AlertKind::Tampered, tr!("Le fichier principal du serveur a été modifié depuis son installation."), main,
                    err!("Démarrage bloqué : le fichier principal du serveur a été modifié depuis son installation (logiciel malveillant ou modification manuelle)."; "Réinstalle la version (onglet Gestion › Version) ou restaure un backup. Si c'est toi qui l'as remplacé, accepte la modification dans l'alerte de l'Aperçu.")));
            }
            if !libs.is_empty() {
                problems.push((AlertKind::Tampered, tr!("Des bibliothèques du serveur (dossier libraries) ont été modifiées depuis leur installation."), libs,
                    err!("Démarrage bloqué : des bibliothèques du serveur ont été modifiées depuis leur installation."; "Réinstalle la version (onglet Gestion › Version) ou restaure un backup.")));
            }
            let r = c.content_snapshot.get_or_insert_with(|| snap.clone());
            // Contenu déjà accepté sous un autre nom : Bukkit a installé un fichier de plugins/update.
            let accepted: BTreeSet<String> = r.values().cloned().collect();
            for (k, v) in &snap { if accepted.contains(v) { r.insert(k.clone(), v.clone()); } }
            let d = guard::diff(r, &snap);
            if !d.changed.is_empty() {
                problems.push((AlertKind::ContentChanged, tr!("Des mods ou plugins ont été MODIFIÉS en dehors de l'application."), d.changed,
                    err!("Démarrage bloqué : des fichiers de mods ou plugins ont été modifiés en dehors de l'application."; "Un mod malveillant peut en modifier d'autres. Restaure un backup, ou accepte la modification dans l'alerte de l'Aperçu si c'est toi.")));
            }
            if !d.added.is_empty() {
                problems.push((AlertKind::ContentChanged, tr!("Des mods ou plugins ont été ajoutés en dehors de l'application (sans vérification)."), d.added,
                    err!("Démarrage bloqué : des mods ou plugins ont été ajoutés sans vérification."; "Si tu les as ajoutés toi-même, accepte la modification dans l'alerte de l'onglet Aperçu, puis redémarre.")));
            }
            // Fichiers retirés à la main : simple mise à jour de la référence.
            if problems.is_empty() { r.retain(|k, _| snap.contains_key(k)); }
        })?;
        let first = problems.first().map(|p| p.3.clone());
        for (kind, message, files, _) in problems {
            self.alert(id, kind, message, files.keys().cloned().collect(), Some(files));
        }
        if first.is_none() {
            self.check_ops(id).await?;
        }
        self.save().await?;
        first.map_or(Ok(()), Err)
    }

    fn alert(&self, id: &str, kind: AlertKind, message: String, mut detail: Vec<String>, files: Option<Hashes>) {
        if detail.len() > 30 {
            let more = detail.len() - 30;
            detail.truncate(30);
            detail.push(format!("… +{more}"));
        }
        let name = self.0.with(id, |s| {
            let a = &mut s.cfg.security_alerts;
            a.retain(|x| x.kind != kind || x.message != message);
            a.insert(0, SecurityAlert { id: random_hex(4), kind, at: now_iso(), message: message.clone(), detail, files });
            a.truncate(20);
            s.cfg.name.clone()
        });
        self.0.say(id, tr!("ALERTE SÉCURITÉ : {0}", message));
        self.0.notify(tr!("Alerte de sécurité"), format!("{} : {message}", name.unwrap_or_default()), Some(id));
    }

    async fn check_ops(&self, id: &str) -> Result<()> {
        let dir = self.cfg(id)?.dir;
        let ops = blocking(move || Ok(guard::read_ops(&dir))).await?;
        let fresh = self.0.with(id, |s| {
            let known = s.cfg.known_ops.get_or_insert_with(|| ops.clone());
            let fresh: Vec<String> = ops.into_iter().filter(|o| !known.contains(o)).collect();
            known.extend(fresh.iter().cloned());
            fresh
        })?;
        if !fresh.is_empty() {
            self.alert(id, AlertKind::NewOp, tr!("Nouvel opérateur ajouté sans passer par l'application : {0}.", fresh.join(", ")), fresh, None);
            self.save().await?;
        }
        Ok(())
    }

    /// Opérateur nommé depuis l'application : ce n'est pas une anomalie.
    pub(crate) fn track_op(&self, id: &str, command: &str) {
        let mut w = command.trim().trim_start_matches('/').split_whitespace();
        let (Some(c), Some(name)) = (w.next().map(str::to_lowercase), w.next().map(str::to_lowercase)) else { return };
        let add = match c.trim_start_matches("minecraft:") { "op" => true, "deop" => false, _ => return };
        let _ = self.0.with(id, |s| {
            let k = s.cfg.known_ops.get_or_insert_default();
            k.retain(|o| *o != name);
            if add { k.push(name); }
        });
    }

    /// `trust` : « c'est moi ». N'accepte que les fichiers de l'alerte, et seulement s'ils n'ont pas encore changé depuis.
    pub async fn resolve_alert(&self, id: &str, alert: &str, trust: bool) -> Result<()> {
        let cfg = self.cfg(id)?;
        let Some(a) = cfg.security_alerts.iter().find(|a| a.id == alert).cloned() else { return Ok(()) };
        if let (true, Some(files)) = (trust, a.files) {
            let c = cfg.clone();
            let (sha, deps, snap) = blocking(move || Ok((c.launch.as_ref().and_then(|l| guard::hash_launch(&c.dir, l)), guard::launch_deps(&c.dir, c.launch.as_ref())?, guard::content_snapshot(&c.dir)?))).await?;
            self.0.with(id, |s| {
                let c = &mut s.cfg;
                let target = c.launch.as_ref().map(|l| l.file().to_owned()).unwrap_or_default();
                for (f, h) in files {
                    if a.kind == AlertKind::ContentChanged {
                        if snap.get(&f) == Some(&h) { c.content_snapshot.get_or_insert_default().insert(f, h); }
                    } else if f == target {
                        if sha.as_ref() == Some(&h) { c.launch_sha256 = Some(h); }
                    } else if deps.get(&f) == Some(&h) {
                        c.launch_deps.get_or_insert_default().insert(f, h);
                    }
                }
            })?;
        } else if !trust && a.kind == AlertKind::NewOp {
            let bad: Vec<String> = a.detail.iter().filter(|p| (3..=16).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).cloned().collect();
            if let Ok(Some(p)) = self.0.with(id, |s| s.proc.clone().filter(|_| s.ready())) {
                for b in &bad { let _ = p.send(&format!("deop {b}")); }
                tokio::time::sleep(Duration::from_millis(1200)).await;
            }
            // Dans tous les cas, retrait direct : cas d'un fichier modifié à la main ou par un mod.
            let (f, names) = (cfg.dir.join("ops.json"), bad.clone());
            blocking(move || remove_names(&f, &names)).await?;
            self.0.with(id, |s| s.cfg.known_ops.get_or_insert_default().retain(|o| !bad.contains(o)))?;
        }
        self.0.with(id, |s| s.cfg.security_alerts.retain(|x| x.id != alert))?;
        self.0.touch();
        self.save().await
    }
}

/// Retire des joueurs d'un fichier officiel (ops.json, whitelist.json, banned-players.json).
pub(crate) fn remove_names(file: &std::path::Path, names: &[String]) -> Result<()> {
    let l: Vec<Value> = fs_safe::read_json(file)?.unwrap_or_default();
    let kept: Vec<Value> = l.into_iter().filter(|e| !e["name"].as_str().is_some_and(|n| names.iter().any(|x| x.eq_ignore_ascii_case(n)))).collect();
    fs_safe::write_json(file, &kept)
}

/// 1.2.6 et avant : l'empreinte globale des bibliothèques devient une empreinte par fichier. Déjà modifiées, elles
/// restent sans référence, donc signalées.
fn migrate_libs(c: &mut ServerConfig, deps: &Hashes) {
    if c.launch_deps.is_none() {
        let intact = c.libs_sha256.is_none() || c.libs_sha256 == guard::legacy_libs(deps);
        c.launch_deps = Some(deps.iter().filter(|(f, _)| intact || !guard::is_library(f)).map(|(a, b)| (a.clone(), b.clone())).collect());
        c.libs_sha256 = None;
    }
}

fn view(s: &Server) -> View {
    let lan = s.cfg.network == NetworkMode::Lan;
    let mut cfg = s.cfg.clone();
    let webhook = cfg.discord.as_ref().map(|d| discord::mask(&d.url));
    // Le jeton du webhook ne sort jamais du gestionnaire.
    if let Some(d) = &mut cfg.discord { d.url.clear(); }
    View {
        status: s.status, alive: s.alive(), busy: s.busy || s.launching.is_some(), whitelist: s.whitelist, players: s.proc.as_ref().map(|p| p.players()).unwrap_or_default(), orphan: s.orphan.is_some(),
        progress: s.progress.clone(), ports: s.ports.clone(), suspects: s.suspects.clone(), network_pending: (s.alive() && s.started_on_lan != lan).then_some(s.started_on_lan), webhook, cfg,
    }
}

pub(crate) fn unhex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let n = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    if b.len() % 2 != 0 { return None; }
    b.chunks(2).map(|p| Some((n(p[0])? << 4) | n(p[1])?)).collect()
}

/// Paper : « [X] Enabling X v1 » ; Youer (journal traduit) : « [X]: Activation de X v1 ».
fn enabled_plugin(l: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\[([A-Za-z0-9_.-]{2,40})\]:? (?:Enabling|Activation de) ([A-Za-z0-9_.-]{2,40}) v").unwrap());
    RE.captures(l).filter(|c| c[1] == c[2]).map(|c| c[1].to_owned())
}

fn startup_step(l: &str) -> Option<(String, Option<f32>)> {
    static MODS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"Loading (\d+) mods").unwrap());
    static PLUG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\[([A-Za-z0-9_.-]{2,40})\]:? (?:Loading|Chargement)").unwrap());
    if let Some(p) = l.split("Preparing spawn area: ").nth(1).and_then(|r| r.split('%').next()?.parse::<f32>().ok()) {
        return Some((tr!("Préparation du monde"), Some((p / 100.0).clamp(0.0, 1.0))));
    }
    if let Some(c) = MODS.captures(l) { return Some((tr!("Chargement de {0} mods", c[1]), None)); }
    if l.contains("Preparing level") || l.contains("Preparing start region") { return Some((tr!("Préparation du monde"), None)); }
    if let Some(c) = PLUG.captures(l) { return Some((tr!("Chargement des plugins ({0})", c[1]), None)); }
    l.to_lowercase().contains("starting minecraft server").then(|| (tr!("Lancement du serveur"), None))
}
