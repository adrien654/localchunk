//! Ouvre une COPIE des données d'une version 1.x et vérifie que rien ne se perd. N'affiche aucun nom ni secret.
use lc_gestion::manager::{Manager, Paths};
use serde_json::Value;
use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let d = PathBuf::from(std::env::args().nth(1).unwrap());
    let read = || serde_json::from_slice::<Vec<Value>>(&std::fs::read(d.join("servers.json")).unwrap()).unwrap();
    let before = read();
    let m = Manager::load(Paths { data: d.clone(), servers: d.join("serveurs"), backups: d.join("backups") }).unwrap();
    println!("{} serveur(s) dans le fichier, {} ouvert(s)", before.len(), m.list().len());
    m.save().await.unwrap();
    let after = read();
    let mut lost = 0;
    for b in &before {
        let a = after.iter().find(|a| a["id"] == b["id"]).unwrap();
        for (k, v) in b.as_object().unwrap() {
            // Vide, nul ou absent : même chose. Le webhook change de chiffrement.
            let nothing = v.is_null() || v.as_array().is_some_and(Vec::is_empty);
            if k != "discord" && a[k] != *v && !(nothing && (a[k].is_null() || a[k].as_array().is_some_and(Vec::is_empty))) {
                lost += 1;
                println!("   différent : {k}");
            }
        }
        if !b["discord"].is_null() {
            println!("   webhook repris : {}", a["discord"]["url"].as_str().is_some_and(|u| u.starts_with("enc2:")));
        }
    }
    println!("champs perdus ou changés : {lost}");
    for s in m.list() {
        println!("   {} {} | dossier présent : {} | lancement connu : {} | whitelist : {} | backups : {}", s.cfg.kind.label(), s.cfg.mc_version, s.cfg.dir.is_dir(), s.cfg.launch.is_some(), s.whitelist, m.backup_list(&s.cfg.id).map_or(0, |l| l.len()));
    }
}
