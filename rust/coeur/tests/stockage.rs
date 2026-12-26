//! Fichier de réglages : ce qui est écrit sur le disque, et ce qui se passe s'il est abîmé ou trafiqué.
#![cfg(windows)]
use lc_coeur::code::Code;
use lc_coeur::secret;
use lc_coeur::store::Store;
use std::fs;
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lc-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn rien_en_clair_et_relecture_identique() {
    let d = dir("clair");
    let code = Code::generate();
    let mut s = Store::load(&d);
    let id = s.identity();
    s.remember([7; 32], &code, "Chez Léa").unwrap();
    s.set_player_name("Alex").unwrap();
    let raw = fs::read_to_string(d.join("client2.json")).unwrap();
    for secret in [code.as_str().to_owned(), code.as_str().replace('-', ""), lc_coeur::code::hex(id.as_ref()), lc_coeur::code::hex(code.as_str().as_bytes())] {
        assert!(!raw.contains(&secret), "secret lisible dans le fichier");
    }
    let mut again = Store::load(&d);
    assert_eq!(*again.identity(), *id);
    let inv = again.servers()[0].invite().unwrap();
    assert_eq!((inv.host, inv.code == code), (Some([7; 32]), true));
    assert_eq!(again.pinned(&code), Some([7; 32]));
    // Même serveur rejoint deux fois : une seule ligne.
    again.remember([7; 32], &Code::generate(), "Chez Léa").unwrap();
    // Menu du premier lancement : montré une seule fois.
    assert!(!again.welcomed());
    again.end_welcome().unwrap();
    assert!(Store::load(&d).welcomed());
    assert_eq!(again.servers().len(), 1);
    assert!(!d.join("client2.tmp").exists());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn fichier_abime_ou_trafique() {
    let d = dir("abime");
    for bad in ["", "{", "7", "{\"servers\":7}", "\u{0}\u{0}\u{0}"] {
        fs::write(d.join("client2.json"), bad).unwrap();
        let mut s = Store::load(&d);
        assert!(s.servers().is_empty());
        s.identity();
        assert!(d.join("client2.illisible.json").exists(), "l'ancien fichier est gardé");
        fs::remove_file(d.join("client2.illisible.json")).unwrap();
    }
    // Ligne trafiquée : nom piégé nettoyé, identité invalide écartée, code illisible refusé sans plantage.
    let k = "ab".repeat(32);
    fs::write(d.join("client2.json"), format!(r#"{{"player_name":"<b>{}","identity":"zz","servers":[{{"host":"{k}","name":"\u202e<x>","code":"é1","last_join":99999999999999}},{{"host":"court","name":"a","code":"","last_join":null}}]}}"#, "a".repeat(900))).unwrap();
    let mut s = Store::load(&d);
    assert_eq!((s.servers().len(), s.servers()[0].name.as_str(), s.player_name().len()), (1, "x", 40));
    assert!(s.servers()[0].invite().is_none());
    assert_ne!(*s.identity(), [0; 32]);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn chiffrement_du_systeme() {
    let a = secret::seal(b"AB12-CD34").unwrap();
    assert_eq!(secret::open(&a).unwrap().as_slice(), b"AB12-CD34");
    let mut b = a.clone();
    *b.last_mut().unwrap() ^= 1;
    assert!(secret::open(&b).is_err() && secret::open(&[]).is_err());
}

/// Dossier de la version 1.x, avec les secrets chiffrés comme le faisait Electron.
#[test]
fn reprise_de_la_version_1() {
    let d = dir("reprise");
    let seal = secret::fake_v1(&d);
    let (code, k) = (Code::generate(), "ab".repeat(32));
    let old = format!(r#"{{"playerName":"Léa","identity":"","servers":[{{"id":"1","name":"Chez Tom","serverKey":"{k}","code":"{}","lastJoin":"2026-12-25T21:04:05.123Z"}},{{"id":"2","name":"x","serverKey":"{k}","code":"AAAA","lastJoin":null}},{{"id":"3","name":"x","serverKey":"court","code":"{}","lastJoin":null}}]}}"#, seal(code.as_str()), seal(code.as_str()));
    fs::write(d.join("client.json"), &old).unwrap();
    fs::write(d.join("language.json"), r#"{"lang":"de"}"#).unwrap();
    let s = Store::load(&d);
    assert_eq!((s.player_name(), s.lang(), s.servers().len()), ("Léa", Some("de"), 1));
    let one = &s.servers()[0];
    assert_eq!((one.name.as_str(), one.last_join, one.host.as_str()), ("Chez Tom", Some(1_798_232_645), k.as_str()));
    assert!(one.invite().unwrap().code == code);
    assert_eq!(fs::read_to_string(d.join("client.json")).unwrap(), old, "ancien fichier intact");
    // Ensuite, seul le nouveau fichier compte : un serveur oublié ne revient pas.
    let mut s = Store::load(&d);
    s.forget(&k).unwrap();
    assert!(Store::load(&d).servers().is_empty());
    fs::remove_dir_all(d).unwrap();
}
