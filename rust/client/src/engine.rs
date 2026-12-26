//! Moteur du Client, sur ses propres fils : réseau, chiffrement et disque. L'interface lui envoie des ordres et
//! reçoit des nouvelles, sans jamais attendre.
use lc_interface::instance;
use lc_coeur::code::Invite;
use lc_coeur::guest::{Guest, View};
use lc_coeur::host::Key;
use lc_coeur::net::Net;
use lc_coeur::presence::Presence;
use lc_coeur::store::{Saved, Store};
use lc_coeur::update::Updater;
use lc_coeur::{UserError, secret};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

pub enum Cmd {
    Prepare(Invite),
    Join { invite: Invite, name: String, save: bool },
    JoinSaved(Key),
    Leave,
    Probe,
    Forget(String),
    SetLang(&'static str),
    Search(Updater),
    /// Menu du premier lancement terminé : nom du joueur.
    Welcomed(String),
    Quit,
}

pub enum Event {
    View(View),
    Servers(Vec<Saved>),
    Joining(bool),
    Failed(UserError),
    /// Second lancement : fenêtre au premier plan, et lien éventuel.
    Opened(Option<Invite>),
}

pub struct Engine {
    tx: UnboundedSender<Cmd>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    pub fn start(store: Store, dir: PathBuf, update: Updater, presence: Presence) -> (Self, UnboundedReceiver<Event>) {
        let (tx, cmds) = unbounded_channel();
        let (events, rx) = unbounded_channel();
        let thread = std::thread::Builder::new().name("moteur".into()).spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("fils d'exécution");
            rt.block_on(run(store, dir, cmds, events, update, presence));
            rt.shutdown_timeout(Duration::from_millis(500));
        });
        (Self { tx, thread: thread.ok() }, rx)
    }

    /// Recherche demandée par l'utilisateur.
    pub fn search(&self, u: Updater) {
        self.send(Cmd::Search(u));
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    /// Prévient l'hôte du départ. Limité dans le temps : fermer la fenêtre ne doit pas traîner.
    pub fn stop(&mut self) {
        self.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn network() -> Net {
    #[cfg(feature = "essai")]
    if let Some(url) = std::env::var("LC_ANNUAIRE").ok().and_then(|u| u.parse().ok()) {
        return Net::local(url);
    }
    Net::public()
}

const SAVED_HINT: &str = "Si l'hôte a généré un nouveau code, l'ancien ne marche plus : demande-lui le nouveau et entre-le dans « Rejoindre ». Sinon, vérifie que son serveur est allumé.";
const UNREADABLE: UserError = UserError::new("Code enregistré illisible.", "Oublie ce serveur et rejoins-le à nouveau avec son code.");
const NO_STORE: UserError = UserError::new("Stockage sécurisé indisponible.", "Active le trousseau de clés ou rejoins sans enregistrer le serveur.");

type Done = (Invite, bool, Result<(Key, Option<String>), UserError>);

async fn run(mut store: Store, dir: PathBuf, mut cmds: UnboundedReceiver<Cmd>, events: UnboundedSender<Event>, update: Updater, presence: Presence) {
    // Premier lancement : rien n'est contacté avant que l'utilisateur ait vu les choix. Une version d'essai ne contacte
    // jamais ni GitHub ni Discord.
    let online = || {
        if !cfg!(feature = "essai") {
            tokio::spawn(update.clone().run());
            tokio::spawn(presence.clone().run());
        }
    };
    if store.welcomed() { online(); }
    let guest = Guest::new(network(), store.identity());
    let mut view = guest.subscribe();
    let (done_tx, mut done) = unbounded_channel::<Done>();
    let (link_tx, mut links) = unbounded_channel::<String>();
    tokio::spawn(async move { instance::serve("client", &dir, link_tx).await });
    let mut joining: Option<JoinHandle<()>> = None;
    let say = |e| {
        let _ = events.send(e);
    };
    loop {
        tokio::select! {
            Ok(()) = view.changed() => say(Event::View(view.borrow_and_update().clone())),
            Some(l) = links.recv() => say(Event::Opened(Invite::parse(&l))),
            Some((invite, save, r)) = done.recv() => {
                joining = None;
                say(Event::Joining(false));
                match r {
                    Ok((host, name)) if save => {
                        let name = name.or(invite.name).unwrap_or_default();
                        if let Err(e) = store.remember(host, &invite.code, &name) { say(Event::Failed(e)); }
                        say(Event::Servers(store.servers().to_vec()));
                    }
                    Ok(_) => {}
                    Err(e) => say(Event::Failed(e)),
                }
            }
            c = cmds.recv() => {
                let start = match c {
                    None | Some(Cmd::Quit) => {
                        if let Some(j) = joining.take() { j.abort(); }
                        return guest.leave().await;
                    }
                    Some(Cmd::Welcomed(name)) => {
                        if !store.welcomed() { online(); }
                        for r in [store.set_player_name(&name), store.end_welcome()] { if let Err(e) = r { say(Event::Failed(e)); } }
                        None
                    }
                    Some(Cmd::Search(u)) => {
                        tokio::spawn(async move { u.check(true).await });
                        None
                    }
                    Some(Cmd::Prepare(mut i)) => {
                        i.host = i.host.or_else(|| store.pinned(&i.code));
                        i.name = None;
                        let g = guest.clone();
                        tokio::spawn(async move { g.prepare(i).await });
                        None
                    }
                    Some(Cmd::Join { mut invite, name, save }) => {
                        if save && secret::seal(b"essai").is_err() {
                            say(Event::Joining(false));
                            say(Event::Failed(NO_STORE));
                            continue;
                        }
                        if let Err(e) = store.set_player_name(&name) { say(Event::Failed(e)); }
                        // Serveur déjà enregistré avec ce code : son identité reste épinglée.
                        invite.host = invite.host.or_else(|| store.pinned(&invite.code));
                        Some((invite, save, false))
                    }
                    Some(Cmd::JoinSaved(k)) => match store.servers().iter().find(|s| s.key() == Some(k)).and_then(Saved::invite) {
                        Some(i) => Some((i, true, true)),
                        None => { say(Event::Joining(false)); say(Event::Failed(UNREADABLE)); None }
                    },
                    Some(Cmd::Leave) => {
                        if let Some(j) = joining.take() { j.abort(); say(Event::Joining(false)); }
                        guest.leave_now();
                        None
                    }
                    Some(Cmd::Probe) => {
                        let g = guest.clone();
                        tokio::spawn(async move { g.probe().await });
                        None
                    }
                    Some(Cmd::Forget(host)) => {
                        if let Err(e) = store.forget(&host) { say(Event::Failed(e)); }
                        say(Event::Servers(store.servers().to_vec()));
                        None
                    }
                    Some(Cmd::SetLang(l)) => {
                        if let Err(e) = store.set_lang(l) { say(Event::Failed(e)); }
                        None
                    }
                };
                if let Some((invite, save, saved)) = start {
                    if let Some(j) = joining.take() { j.abort(); }
                    say(Event::Joining(true));
                    let (g, tx) = (guest.clone(), done_tx.clone());
                    let name = Some(store.player_name().to_owned()).filter(|n| !n.is_empty());
                    joining = Some(tokio::spawn(async move {
                        // Même forme que la préparation, pour en profiter : le nom affiché n'en fait pas partie.
                        let r = g.join(Invite { name: None, ..invite.clone() }, name, 25565).await;
                        let r = r.map(|j| (j.host, j.server_name)).map_err(|e| if saved { UserError { hint: SAVED_HINT, ..e } } else { e });
                        let _ = tx.send((invite, save, r));
                    }));
                }
            }
        }
    }
}
