//! LocalChunk Client : rejoint le serveur Minecraft d'un ami par un code ou un lien.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod engine;

use gpui::{App, AppContext, Bounds, Focusable, WindowBounds, WindowOptions, px, size};
use lc_coeur::presence::Presence;
use lc_coeur::store::Store;
use lc_coeur::update::Updater;
use lc_interface::{i18n, input, instance};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// Même dossier que la version 1.x, dont les serveurs enregistrés sont repris.
fn data_dir() -> PathBuf {
    #[cfg(feature = "essai")]
    if let Some(d) = std::env::var_os("LC_CLIENT_TEST_ROOT") {
        return d.into();
    }
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) { var("APPDATA") } else { var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config"))) };
    base.unwrap_or_else(std::env::temp_dir).join("LocalChunk Client")
}

/// Les liens localchunk:// ouvrent cette application, même portable. Rien n'est écrit si c'est déjà le cas.
#[cfg(windows)]
fn own_links() -> windows_registry::Result<()> {
    const KEY: &str = r"Software\Classes\localchunk";
    let Ok(exe) = std::env::current_exe() else { return Ok(()) };
    let want = format!("\"{}\" \"%1\"", exe.display());
    let user = windows_registry::CURRENT_USER;
    let command = format!(r"{KEY}\shell\open\command");
    if user.open(&command).and_then(|k| k.get_string("")).is_ok_and(|v| v == want) {
        return Ok(());
    }
    let k = user.create(KEY)?;
    k.set_string("", "URL:LocalChunk")?;
    k.set_string("URL Protocol", "")?;
    user.create(command)?.set_string("", &want)
}

/// Essais automatiques : la fenêtre ne prend jamais le premier plan à la personne qui utilise le PC.
pub fn discreet() -> bool {
    cfg!(feature = "essai") && std::env::var_os("LC_DISCRET").is_some()
}

fn main() {
    let dir = data_dir();
    let link = std::env::args().skip(1).find(|a| a.len() <= 400 && a.to_ascii_lowercase().starts_with("localchunk://")).unwrap_or_default();
    // Verrou gardé jusqu'à la fin : la version 1.x ne peut pas s'ouvrir en même temps.
    let _mine = instance::lock(&dir);
    if _mine.is_none() && instance::hand_over("client", &dir, &link) {
        return;
    }
    let store = Store::load(&dir);
    let system = || sys_locale::get_locale().unwrap_or_default();
    lc_interface::langues!();
    i18n::set(&store.lang().map_or_else(system, str::to_owned));

    // Une version d'essai ne touche pas aux réglages du PC.
    #[cfg(windows)]
    if !cfg!(feature = "essai") {
        let _ = std::thread::Builder::new().name("liens".into()).spawn(own_links);
    }
    let update = Updater::new("client", env!("CARGO_PKG_VERSION"), dir.clone());
    let presence = Presence::new(dir.clone());
    let wanted = Rc::new(std::cell::Cell::new(false));
    let (last, asked) = (update.clone(), wanted.clone());
    let running = Rc::new(RefCell::new(None));
    let keep = running.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        // Identité Windows, la même que celle des raccourcis : icône, épinglage et notifications. Une version d'essai a la
        // sienne, pour ne jamais se mélanger au LocalChunk installé.
        cx.set_app_identity(if cfg!(feature = "essai") { "local.localchunk.client.essai" } else { "local.localchunk.client" }, "LocalChunk Client");
        input::bind_keys(cx);
        app::bind_keys(cx);
        let first = app::First { welcome: !store.welcomed(), name: store.player_name().to_owned(), servers: store.servers().to_vec(), invite: lc_coeur::code::Invite::parse(&link) };
        // Le moteur démarre en parallèle : la fenêtre s'ouvre sans l'attendre.
        let (engine, events) = engine::Engine::start(store, dir, update.clone(), presence.clone());
        let engine = Rc::new(RefCell::new(engine));
        *keep.borrow_mut() = Some(engine.clone());
        let bounds = Bounds::centered(None, size(px(980.), px(680.)), cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(760.), px(520.))),
            titlebar: Some(gpui::TitlebarOptions { title: Some(i18n::t("LocalChunk Client")), ..Default::default() }),
            focus: !discreet(),
            app_id: Some("com.localchunk.client".into()),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| app::Client::new(first, app::Extras { update, presence, wanted }, engine, events, window, cx));
            let field = view.read(cx).first_input();
            window.focus(&field.focus_handle(cx), cx);
            view
        })
        .detach();
        if !discreet() {
            cx.activate(true);
        }
    });
    if let Some(e) = running.borrow().as_ref() {
        e.borrow_mut().stop();
    }
    // Mise à jour vérifiée et prête : installée une fois tout fermé.
    let auto = last.subscribe().borrow().auto;
    if let Some(r) = last.ready().filter(|_| auto || asked.get()) {
        let _ = r.install();
    }
}
