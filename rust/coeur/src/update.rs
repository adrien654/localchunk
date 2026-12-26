//! Mises à jour signées, communes aux deux applications.
//!
//! Le manifeste est signé Ed25519 par la clé du projet, gardée hors du dépôt : un compte GitHub piraté ne suffit pas
//! à pousser une fausse version. Chaque fichier est vérifié (SHA-512 et taille) au téléchargement puis juste avant
//! d'être lancé, et une version plus ancienne n'est jamais acceptée.
use crate::download::{self, Algo, Hash, Hasher};
use crate::fs_safe::{random_hex, read_json, remove_dir, write_json};
use crate::text::Result;
use crate::{bail, tr};
use base64::Engine;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

const REPO: &str = "adrien654/localchunk";
const KEY: &str = "CNYTO2oWPOZvw+eOomYOYAJDh6Wflt1qhL4dv5Uq6Cs=";
const MANIFEST: &str = "localchunk-update.json";
/// Option donnée à la nouvelle version : l'ancienne est peut-être encore en train de se fermer.
pub const UPDATED: &str = "--updated";
const EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading,
    Ready,
    Error,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub status: Status,
    pub available: Option<String>,
    pub notes: Option<String>,
    pub progress: Option<f32>,
    pub auto: bool,
    pub portable: bool,
    /// Paquet .deb : c'est le système qui installe, l'application donne seulement l'adresse.
    pub page: Option<String>,
}

/// Façon dont cette application est installée.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Place {
    Installed,
    Portable(PathBuf),
    AppImage(PathBuf),
    System,
}

impl Place {
    pub fn here() -> Self {
        let exe = std::env::current_exe().unwrap_or_default();
        if cfg!(windows) {
            // Le programme de désinstallation est posé à côté par l'installeur.
            let near = exe.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
            let installed = near.into_iter().any(|e| { let n = e.file_name().to_string_lossy().to_lowercase(); n.starts_with("uninstall localchunk") && n.ends_with(".exe") });
            return if installed { Self::Installed } else { Self::Portable(exe) };
        }
        match std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file()) { Some(p) => Self::AppImage(p), None => Self::System }
    }

    fn kind(&self) -> Option<&'static str> {
        match self { Self::Installed => Some("setup"), Self::Portable(_) => Some("portable"), Self::AppImage(_) => Some("appimage"), Self::System => None }
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct File {
    pub name: String,
    pub sha512: String,
    pub size: u64,
}

#[derive(Deserialize, Debug)]
pub struct Manifest {
    product: String,
    pub version: String,
    #[serde(default)]
    notes: String,
    pub files: HashMap<String, File>,
}

#[derive(Deserialize)]
struct Release {
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// « 2.0.0-alpha.1 » → ([2, 0, 0], préversion).
fn parse(v: &str) -> Option<([u32; 3], bool)> {
    let (n, pre) = v.split_once('-').map_or((v, false), |(n, _)| (n, true));
    let p: Vec<u32> = n.split('.').map(|x| if x.len() <= 4 && x.bytes().all(|b| b.is_ascii_digit()) { x.parse().ok() } else { None }).collect::<Option<_>>()?;
    Some((p.try_into().ok()?, pre))
}

/// `a` est-elle plus récente que `b` ? Une version illisible n'est jamais plus récente.
pub fn newer(a: &str, b: &str) -> bool {
    match (parse(a), parse(b)) { (Some((x, p)), Some((y, q))) => x > y || (x == y && !p && q), _ => false }
}

fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    b.len() <= 125 && b.first().is_some_and(u8::is_ascii_alphanumeric) && b.iter().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c)) && [".exe", ".AppImage", ".deb"].iter().any(|e| n.len() > e.len() && n.ends_with(e))
}

/// Signature puis forme du manifeste.
pub fn verify(text: &str, sig: &str, key: &str) -> Result<Manifest> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let raw = |s: &str| b64.decode(s.trim()).ok();
    let good = (|| {
        let key = iroh::PublicKey::from_bytes(&raw(key)?.try_into().ok()?).ok()?;
        let sig = iroh::Signature::from_bytes(&raw(sig)?.try_into().ok()?);
        key.verify(text.as_bytes(), &sig).ok()
    })();
    if good.is_none() { bail!("signature de mise à jour invalide"; "") }
    match serde_json::from_str::<Manifest>(text) {
        Ok(m) if m.product == "localchunk" && parse(&m.version).is_some_and(|v| !v.1) && m.files.values().all(|f| valid_name(&f.name) && Hash::new(Algo::Sha512, &f.sha512).is_some() && (1..=1 << 30).contains(&f.size)) => Ok(m),
        _ => bail!("manifeste de mise à jour invalide"; ""),
    }
}

/// Fichier intact, juste avant de le lancer : ni remplacé, ni lien.
fn intact(p: &Path, f: &File) -> bool {
    let ok = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() == f.size);
    let sum = || {
        let (mut r, mut h, mut buf) = (std::fs::File::open(p).ok()?, Hasher::new(Algo::Sha512), vec![0; 1 << 20]);
        loop { match r.read(&mut buf).ok()? { 0 => return Some(h.hex()), n => h.update(&buf[..n]) } }
    };
    ok && sum().is_some_and(|s| s == f.sha512.to_ascii_lowercase())
}

/// Mise à jour prête à être installée.
#[derive(Clone)]
pub struct Ready {
    pub file: PathBuf,
    pub info: File,
    pub place: Place,
}

impl Ready {
    /// Lance l'installation. L'application doit quitter juste après.
    pub async fn apply(self) -> Result<()> {
        tokio::task::spawn_blocking(move || self.install()).await?
    }

    pub fn install(&self) -> Result<()> {
        if !intact(&self.file, &self.info) { bail!("Le fichier de mise à jour a été modifié. Téléchargement à refaire."; "") }
        match &self.place {
            Place::Installed => start(&self.file, &["/S", UPDATED, "--force-run"]),
            Place::Portable(exe) | Place::AppImage(exe) => {
                self.swap(exe)?;
                start(exe, &[UPDATED])
            }
            Place::System => Ok(()),
        }
    }

    /// Remplace l'exécutable. Le nouveau est vérifié à sa place définitive avant de toucher à l'ancien.
    pub fn swap(&self, exe: &Path) -> Result<()> {
        let side = |s: &str| { let mut n = exe.as_os_str().to_owned(); n.push(s); PathBuf::from(n) };
        let (new, old) = (side(&format!(".{}.new", random_hex(8))), side(".old"));
        let r = (|| {
            std::fs::copy(&self.file, &new)?;
            if !intact(&new, &self.info) { bail!("Le fichier de mise à jour a été modifié. Téléchargement à refaire."; "") }
            #[cfg(unix)]
            std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            let _ = std::fs::remove_file(&old);
            // Un programme en marche peut être renommé, pas remplacé.
            std::fs::rename(exe, &old)?;
            if let Err(e) = std::fs::rename(&new, exe) {
                let _ = std::fs::rename(&old, exe);
                return Err(e.into());
            }
            Ok(())
        })();
        let _ = std::fs::remove_file(&new);
        r
    }
}

fn start(exe: &Path, args: &[&str]) -> Result<()> {
    let mut c = std::process::Command::new(exe);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // L'AppImage en cours impose ses propres chemins à ses enfants.
    c.env_remove("APPDIR").env_remove("APPIMAGE").env_remove("LD_LIBRARY_PATH");
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    c.spawn()?;
    Ok(())
}

struct Inner {
    app: &'static str,
    current: &'static str,
    data: PathBuf,
    place: Place,
    view: watch::Sender<View>,
    ready: Mutex<Option<Ready>>,
}

#[derive(Clone)]
pub struct Updater(Arc<Inner>);

impl Updater {
    /// `app` : « serveur » ou « client ».
    pub fn new(app: &'static str, current: &'static str, data: PathBuf) -> Self {
        let auto = read_json::<serde_json::Value>(&data.join("update-settings.json")).ok().flatten().is_none_or(|v| v["auto"] != false);
        let place = Place::here();
        let view = watch::Sender::new(View { auto, portable: matches!(place, Place::Portable(_) | Place::AppImage(_)), ..View::default() });
        Self(Arc::new(Inner { app, current, data, place, view, ready: Mutex::default() }))
    }

    pub fn subscribe(&self) -> watch::Receiver<View> {
        self.0.view.subscribe()
    }

    /// Première recherche quinze secondes après l'ouverture (le lancement reste rapide), puis toutes les six heures.
    pub async fn run(self) {
        tokio::time::sleep(Duration::from_secs(15)).await;
        if let Place::Portable(p) | Place::AppImage(p) = &self.0.place {
            let mut old = p.as_os_str().to_owned();
            old.push(".old");
            let _ = std::fs::remove_file(old);
            #[cfg(windows)]
            self.drop_v1_cache();
        }
        loop {
            self.check(false).await;
            tokio::time::sleep(EVERY).await;
        }
    }

    /// La version portable 1.x se décompressait dans un dossier de plusieurs centaines de Mo, devenu inutile.
    #[cfg(windows)]
    fn drop_v1_cache(&self) {
        let name = if self.0.app == "client" { "localchunk-client" } else { "localchunk" };
        if let Some(d) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()) {
            let _ = remove_dir(&d.join("LocalChunk-portable").join(name));
        }
    }

    pub fn set_auto(&self, on: bool) -> Result<()> {
        write_json(&self.0.data.join("update-settings.json"), &serde_json::json!({ "auto": on }))?;
        self.0.view.send_modify(|v| v.auto = on);
        Ok(())
    }

    /// `asked` : demandée par l'utilisateur, donc téléchargée même si l'automatisme est coupé.
    pub async fn check(&self, asked: bool) {
        // Une seule recherche à la fois.
        let go = self.0.view.send_if_modified(|v| { let free = !matches!(v.status, Status::Checking | Status::Downloading | Status::Ready); if free { v.status = Status::Checking; } free });
        if !go { return; }
        let status = match self.look(asked).await { Ok(s) => s, Err(_) => Status::Error };
        self.0.view.send_modify(|v| v.status = status);
    }

    async fn look(&self, asked: bool) -> Result<Status> {
        let me = &self.0;
        let rel: Release = download::json(&format!("https://api.github.com/repos/{REPO}/releases/latest")).await?;
        let asset = |n: &str| rel.assets.iter().find(|a| a.name == n).map(|a| a.browser_download_url.clone());
        let (Some(m), Some(s), false) = (asset(MANIFEST), asset(&format!("{MANIFEST}.sig")), rel.draft || rel.prerelease) else { bail!("aucune mise à jour publiée"; "") };
        let m = verify(&download::text(&m, 256 << 10).await?, &download::text(&s, 1024).await?, KEY)?;
        // Une publication plus ancienne que la dernière déjà vue : réponse périmée, ou quelqu'un cache une mise à jour.
        let seen_file = me.data.join("update-seen.json");
        let seen = read_json::<serde_json::Value>(&seen_file).ok().flatten().and_then(|v| v["version"].as_str().map(str::to_owned));
        if seen.as_deref().is_some_and(|s| newer(s, &m.version)) { bail!("manifeste de mise à jour invalide"; "") }
        if seen.as_deref() != Some(&m.version) { let _ = write_json(&seen_file, &serde_json::json!({ "version": m.version })); }
        if !newer(&m.version, me.current) {
            me.view.send_modify(|v| v.available = None);
            return Ok(Status::UpToDate);
        }
        let notes: String = m.notes.chars().take(2000).collect();
        me.view.send_modify(|v| (v.available, v.notes) = (Some(m.version.clone()), Some(notes).filter(|n| !n.is_empty())));
        let Some(kind) = me.place.kind() else {
            me.view.send_modify(|v| v.page = Some(format!("https://github.com/{REPO}/releases/latest")));
            return Ok(Status::Idle);
        };
        if !asked && !me.view.borrow().auto { return Ok(Status::Idle); }
        let key = format!("{}-{kind}", me.app);
        let Some((info, url)) = m.files.get(&key).and_then(|f| Some((f.clone(), asset(&f.name)?))) else { bail!("fichier {0} absent de la publication", key; "") };
        me.view.send_modify(|v| (v.status, v.progress) = (Status::Downloading, Some(0.0)));
        let dir = me.data.join("updates");
        let _ = remove_dir(&dir);
        let file = dir.join(&info.name);
        let Some(hash) = Hash::new(Algo::Sha512, &info.sha512) else { bail!("fichier de mise à jour invalide"; "") };
        download::file(&url, &file, &hash, Some(info.size), &|r| me.view.send_modify(|v| v.progress = r)).await?;
        *me.ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(Ready { file, info, place: me.place.clone() });
        Ok(Status::Ready)
    }

    /// Mise à jour à installer en quittant.
    pub fn ready(&self) -> Option<Ready> {
        self.0.ready.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

pub fn label(s: Status) -> String {
    match s {
        Status::Idle => tr!("En attente"),
        Status::Checking => tr!("Recherche de mise à jour…"),
        Status::UpToDate => tr!("À jour"),
        Status::Downloading => tr!("Téléchargement et vérification…"),
        Status::Ready => tr!("Mise à jour prête"),
        Status::Error => tr!("Vérification impossible pour le moment"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(text: &str) -> (String, String) {
        let b64 = base64::engine::general_purpose::STANDARD;
        let k = iroh::SecretKey::from_bytes(&[7; 32]);
        (b64.encode(k.sign(text.as_bytes()).to_bytes()), b64.encode(k.public().as_bytes()))
    }
    fn manifest(name: &str, version: &str) -> String {
        format!(r#"{{"product":"localchunk","version":"{version}","date":"x","files":{{"client-setup":{{"name":"{name}","sha512":"{}","size":5}}}}}}"#, "ab".repeat(64))
    }

    #[test]
    fn manifeste() {
        let t = manifest("LocalChunk-Client-Setup-2.0.0.exe", "2.0.0");
        let (sig, key) = signed(&t);
        assert_eq!(verify(&t, &sig, &key).unwrap().version, "2.0.0");
        assert!(verify(&t.replace("2.0.0\"", "2.0.1\""), &sig, &key).is_err());
        assert!(verify(&t, &sig, KEY).is_err());
        for (name, v) in [("../x.exe", "2.0.0"), ("x.bat", "2.0.0"), (".exe", "2.0.0"), ("a b.exe", "2.0.0"), ("x.exe", "2.0"), ("x.exe", "2.0.0-beta")] {
            let t = manifest(name, v);
            let (sig, key) = signed(&t);
            assert!(verify(&t, &sig, &key).is_err(), "{name} {v}");
        }
    }

    #[test]
    fn versions() {
        for (a, b, r) in [("2.0.1", "2.0.0", true), ("2.0.0", "2.0.0", false), ("1.9.9", "2.0.0", false), ("2.0.0", "2.0.0-alpha.1", true), ("2.0.0-alpha.1", "2.0.0", false), ("2.0.10", "2.0.9", true), ("x", "2.0.0", false)] {
            assert_eq!(newer(a, b), r, "{a} {b}");
        }
    }

    #[test]
    fn remplacement() {
        let d = std::env::temp_dir().join(format!("lc-maj-{}", random_hex(6)));
        std::fs::create_dir_all(&d).unwrap();
        let (exe, file) = (d.join("app.exe"), d.join("neuf.exe"));
        std::fs::write(&exe, "vieux").unwrap();
        std::fs::write(&file, "neuf!").unwrap();
        let mut h = Hasher::new(Algo::Sha512);
        h.update(b"neuf!");
        let mut r = Ready { file: file.clone(), info: File { name: "neuf.exe".into(), sha512: h.hex(), size: 5 }, place: Place::Portable(exe.clone()) };
        r.swap(&exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"neuf!");
        assert_eq!(std::fs::read(d.join("app.exe.old")).unwrap(), b"vieux");
        // Fichier modifié après le téléchargement : rien ne bouge.
        std::fs::write(&file, "piege").unwrap();
        r.place = Place::Portable(exe.clone());
        assert!(r.install().is_err() && r.swap(&exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"neuf!");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 3);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
