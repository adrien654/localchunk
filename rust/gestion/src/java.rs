//! Java officiel (Eclipse Adoptium), installé par l'application et contrôlé à chaque démarrage.
use crate::download::{self, Algo, Hash, Progress};
use crate::fs_safe::{self, join_rel, remove_dir, walk};
use crate::model::Hashes;
use crate::text::Result;
#[cfg(not(windows))]
use crate::err;
use crate::{archive, bail, tr};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

const API: &str = "https://api.adoptium.net/v3/assets/latest";
const LTS: [u32; 5] = [8, 11, 17, 21, 25];
#[cfg(windows)]
const TARGET: (&str, &str, &str) = ("windows", ".zip", "java.exe");
#[cfg(not(windows))]
const TARGET: (&str, &str, &str) = ("linux", ".tar.gz", "java");
const ARCH: &str = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x64" };

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    requested: u32,
    major: u32,
    release: String,
    sha256: String,
    java_exe: String,
    #[serde(default)]
    files: Hashes,
    /// `files` couvre tous les fichiers (avant la 1.2.8 : trois seulement).
    #[serde(default)]
    full: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

pub struct Java {
    dir: PathBuf,
    /// Une seule installation à la fois.
    lock: tokio::sync::Mutex<()>,
}

/// Empreintes de TOUS les fichiers : une bibliothèque ajoutée ou remplacée serait chargée par chaque serveur.
fn hash_all(dir: &Path) -> Result<Hashes> {
    let mut out = Hashes::new();
    let files = walk(dir, &|rel, _| rel == "runtime.json", &mut |l| {
        let to = std::fs::read_link(join_rel(dir, l)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        out.insert(l.into(), format!("lien:{to}"));
    })?;
    let paths: Vec<PathBuf> = files.iter().map(|f| f.abs.clone()).collect();
    out.extend(files.into_iter().map(|f| f.rel).zip(fs_safe::sha256_many(&paths)?));
    Ok(out)
}

pub enum Found {
    Ready(PathBuf),
    Missing,
    /// Modifié depuis son installation : retiré, à réinstaller.
    Tampered,
}

impl Java {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, lock: Default::default() }
    }

    pub fn runtimes(&self) -> &Path {
        &self.dir
    }

    fn installed(dir: &Path) -> Result<Found> {
        let file = dir.join("runtime.json");
        let Ok(Some(mut info)) = fs_safe::read_json::<Info>(&file) else { return Ok(Found::Missing) };
        let exe = join_rel(dir, &info.java_exe.replace('\\', "/"));
        if !fs_safe::is_inside(dir, &exe) || !exe.is_file() {
            return Ok(Found::Missing);
        }
        let now = hash_all(dir)?;
        let same = info.files.iter().all(|(k, v)| now.get(k) == Some(v)) && (!info.full || now.len() == info.files.len());
        if !same {
            remove_dir(dir)?;
            return Ok(Found::Tampered);
        }
        if !info.full {
            info.files = now;
            info.full = true;
            fs_safe::write_json(&file, &info)?;
        }
        Ok(Found::Ready(exe))
    }

    /// Chemin de Java, installé si besoin. `tampered` est appelé si une copie modifiée vient d'être retirée.
    pub async fn ensure(&self, major: u32, step: &(dyn Fn(String, Option<f32>) + Send + Sync), tampered: &(dyn Fn() + Send + Sync)) -> Result<PathBuf> {
        if !(8..=99).contains(&major) {
            bail!("Version de Java invalide."; "Recrée le serveur.");
        }
        let _one = self.lock.lock().await;
        let dir = self.dir.join(format!("java-{major}"));
        let d = dir.clone();
        match tokio::task::spawn_blocking(move || Self::installed(&d)).await?? {
            Found::Ready(p) => return Ok(p),
            Found::Tampered => tampered(),
            Found::Missing => {}
        }
        // Version jamais publiée (Java 16…) : la version longue durée supérieure la plus proche.
        let mut found = None;
        for v in std::iter::once(major).chain(LTS.into_iter().filter(|v| *v > major)) {
            let url = format!("{API}/{v}/hotspot?os={}&architecture={ARCH}&image_type=jre&vendor=eclipse", TARGET.0);
            let l: Vec<Value> = match download::json(&url).await {
                Ok(l) => l,
                Err(e) if e.definitive => vec![],
                Err(e) => return Err(e),
            };
            let good = |a: &&Value| {
                let b = &a["binary"];
                b["os"] == TARGET.0 && b["architecture"] == ARCH && b["image_type"] == "jre" && b["package"]["name"].as_str().is_some_and(|n| n.ends_with(TARGET.1))
            };
            if let Some(a) = l.iter().find(good) {
                found = Some((v, a.clone()));
                break;
            }
        }
        let Some((used, asset)) = found else { bail!("Java {0} est introuvable chez Eclipse Adoptium.", major; "Réessaie plus tard ; vérifie ta connexion Internet.") };
        let pkg = &asset["binary"]["package"];
        let (Some(url), Some(hash)) = (pkg["link"].as_str(), pkg["checksum"].as_str().and_then(|h| Hash::new(Algo::Sha256, h))) else {
            bail!("L'empreinte de Java publiée est illisible."; "Réessaie plus tard.")
        };
        let label = tr!("Téléchargement de Java {0}", used);
        let zip = self.dir.join(format!("java-{major}.download{}", TARGET.1));
        let report = |r: Option<f32>| step(label.clone(), r);
        let sha256 = download::file(url, &zip, &hash, pkg["size"].as_u64(), &report as Progress).await?;
        step(tr!("Installation de Java {0}", used), None);
        let release = asset["release_name"].as_str().unwrap_or("").to_owned();
        let tmp = self.dir.join(format!("java-{major}.extracting"));
        let work = (zip.clone(), tmp.clone());
        let done = tokio::task::spawn_blocking(move || {
            let (zip, tmp) = work;
            remove_dir(&tmp)?;
            unpack(&zip, &tmp)?;
            let top: Vec<_> = std::fs::read_dir(&tmp)?.filter_map(Result::ok).filter(|e| e.path().is_dir()).collect();
            let [top] = &top[..] else { bail!("Archive Java inattendue."; "Réessaie plus tard.") };
            let rel = format!("{}/bin/{}", top.file_name().to_string_lossy(), TARGET.2);
            if !join_rel(&tmp, &rel).is_file() {
                bail!("Java est incomplet après installation."; "Réessaie.");
            }
            let info = Info { requested: major, major: used, release, sha256, java_exe: rel.clone(), files: hash_all(&tmp)?, full: true, extra: Map::new() };
            fs_safe::write_json(&tmp.join("runtime.json"), &info)?;
            remove_dir(&dir)?;
            fs_safe::rename_retry(&tmp, &dir, 8)?;
            Ok(join_rel(&dir, &rel))
        })
        .await?;
        let _ = std::fs::remove_file(&zip);
        let _ = remove_dir(&tmp);
        done
    }
}

#[cfg(windows)]
fn unpack(zip: &Path, to: &Path) -> Result<()> {
    archive::extract(zip, to, &archive::Limits { entries: 5000, bytes: 1 << 30 }, &|_| ()).map(drop)
}

/// Archive officielle déjà vérifiée. `tar` du système : chemins absolus et « .. » refusés, aucun droit repris.
#[cfg(not(windows))]
fn unpack(tar: &Path, to: &Path) -> Result<()> {
    let _ = archive::LIMITS;
    std::fs::create_dir_all(to)?;
    let ok = std::process::Command::new("/usr/bin/tar").arg("-xzf").arg(tar).arg("-C").arg(to).args(["--no-same-owner", "--no-same-permissions", "--no-overwrite-dir"]).status()?;
    if ok.success() { Ok(()) } else { Err(err!("Installation de Java impossible (archive illisible)."; "Réessaie plus tard.")) }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_modifie_detecte() {
        let d = std::env::temp_dir().join(format!("lc-java-{}", fs_safe::random_hex(4)));
        let fake = |full: bool| {
            fs_safe::write_atomic(&d.join("jre/bin/java.exe"), b"java").unwrap();
            fs_safe::write_atomic(&d.join("jre/lib/a.dll"), b"a").unwrap();
            let files = if full { hash_all(&d).unwrap() } else { Hashes::new() };
            fs_safe::write_json(&d.join("runtime.json"), &Info { requested: 21, major: 21, release: "x".into(), sha256: "x".into(), java_exe: "jre\\bin\\java.exe".into(), files, full, extra: Map::new() }).unwrap();
        };
        fake(false);
        assert!(matches!(Java::installed(&d).unwrap(), Found::Ready(_)));
        assert!(matches!(Java::installed(&d).unwrap(), Found::Ready(_)));
        std::fs::write(d.join("jre/lib/ajoutee.dll"), "x").unwrap();
        assert!(matches!(Java::installed(&d).unwrap(), Found::Tampered) && !d.exists());
        fake(true);
        std::fs::write(d.join("jre/lib/a.dll"), "b").unwrap();
        assert!(matches!(Java::installed(&d).unwrap(), Found::Tampered));
        assert!(matches!(Java::installed(&d).unwrap(), Found::Missing));
    }
}
