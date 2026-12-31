#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod content;
mod core;
mod defense;
mod panel;
mod settings;
mod tabs;
mod wizard;
mod world;

use gpui::{App, AppContext, Bounds, WindowBounds, WindowOptions, px, size};
use lc_gestion::startup;
use lc_interface::{editor, i18n, input, instance};
use std::cell::RefCell;
use std::rc::Rc;

pub fn discreet() -> bool {
    cfg!(feature = "essai") && std::env::var_os("LC_DISCRET").is_some()
}

pub const STARTUP: &str = if cfg!(feature = "essai") { "LocalChunk Serveur essai" } else { "LocalChunk Serveur" };

fn journal(data: &std::path::Path) {
    let file = data.join("logs").join("app.log");
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        use std::io::Write;
        let _ = file.parent().map(std::fs::create_dir_all);
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > 1 << 20) { let _ = std::fs::remove_file(&file); }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            let _ = writeln!(f, "{} v{} {p}", chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"), env!("CARGO_PKG_VERSION"));
        }
        before(p);
    }));
}

fn main() {
    let paths = core::paths();
    let data = paths.data.clone();
    let mine = instance::lock(&data);
    if mine.is_none() && instance::hand_over("serveur", &data, "") {
        return;
    }
    journal(&data);
    let quiet = startup::asked();
    let _ = startup::refresh(STARTUP);
    lc_interface::langues!();
    i18n::set(&settings::language(&data));

    let refused = if lc_gestion::system::elevated() {
        Some((i18n::t("Lancé en administrateur"), i18n::t("Pour ta sécurité, LocalChunk refuse de fonctionner avec les droits administrateur : les serveurs (et les mods) auraient alors un accès total à ton PC.\n\nFerme-le et relance-le normalement (sans « Exécuter en tant qu'administrateur »).")))
    } else if mine.is_none() {
        Some((i18n::t("LocalChunk Serveur est déjà ouvert"), i18n::t("Une autre version de LocalChunk Serveur gère déjà tes serveurs. Ferme-la, puis relance celle-ci : deux applications sur les mêmes mondes pourraient les abîmer.")))
    } else {
        None
    };
    let core = match refused {
        Some(r) => Err(r),
        None => core::Core::start(paths).map_err(|e| (i18n::t("LocalChunk Serveur n'a pas pu démarrer"), format!("{}\n\n{}", e.message, e.hint).into())),
    };

    let running = Rc::new(RefCell::new(None));
    let keep = running.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_app_identity(if cfg!(feature = "essai") { "local.localchunk.serveur.essai" } else { "local.localchunk.serveur" }, "LocalChunk Serveur");
        lc_interface::widgets::load_fonts(cx);
        lc_interface::theme::Theme::load(&data).apply(cx);
        input::bind_keys(cx);
        editor::bind_keys(cx);
        app::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = |bounds, min| WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(min),
            titlebar: Some(gpui::TitlebarOptions { title: Some(i18n::t("LocalChunk Serveur")), ..Default::default() }),
            focus: !discreet() && !quiet,
            app_id: Some("com.localchunk.serveur".into()),
            ..Default::default()
        };
        match core {
            Ok(core) => {
                let core = Rc::new(core);
                *keep.borrow_mut() = Some(core.clone());
                cx.open_window(options(bounds, size(px(960.), px(600.))), move |window, cx| {
                    if quiet { window.minimize_window(); }
                    cx.new(|cx| app::Server::new(core, window, cx))
                }).detach();
            }
            Err((title, text)) => {
                let b = Bounds::centered(None, size(px(560.), px(300.)), cx);
                cx.open_window(options(b, size(px(480.), px(260.))), move |_, cx| cx.new(|_| app::Refused { title, text })).detach();
            }
        }
        if !discreet() && !quiet { cx.activate(true); }
    });
    if let Some(c) = running.borrow_mut().take() {
        c.rt.block_on(async {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(180), c.m.stop_all()).await;
            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), c.p2p.stop_all()).await;
        });
    }
}
