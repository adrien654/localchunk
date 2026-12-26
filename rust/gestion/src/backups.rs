//! Backups : archive zip avec manifeste, empreinte de chaque fichier, vérifiée avant toute restauration.
//! Même format que les versions 1.x.
use crate::fs_safe::{self, Entry, copy_dir, join_rel, random_hex, remove_dir, rename_retry, sha256_file, sha256_many, walk};
use crate::model::{ServerConfig, ServerType, now_iso};
use crate::process::{Proc, WORLD_SAVED};
use crate::text::{Error, Result};
use crate::{archive, bail, err, tr};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::Digest;
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

const MANIFEST: &str = "__backup__/manifest.json";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Manual,
    BeforeDelete,
    BeforeRestore,
    BeforeImport,
    Scheduled,
    Deployment,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Full,
    Configs,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub id: String,
    pub server_id: String,
    pub server_name: String,
    pub created_at: String,
    pub kind: Kind,
    pub label: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub pinned: bool,
    pub size_bytes: u64,
    pub sha256: String,
    pub file_count: usize,
    #[serde(default)]
    pub hot: bool,
    #[serde(default)]
    pub scope: Scope,
    pub server: Origin,
    pub file: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ServerType,
    pub mc_version: String,
    pub loader_version: Option<String>,
    pub java_major: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format: u32,
    created_at: String,
    server: Origin,
    config: ServerConfig,
    files: Vec<ManifestFile>,
}
#[derive(Serialize, Deserialize)]
struct ManifestFile {
    p: String,
    size: u64,
    sha256: String,
}

/// Jamais sauvegardés : journaux, caches, verrou de monde, et tout ce qui ressemble à un secret.
pub fn excluded(rel: &str, dir: bool) -> bool {
    let l = rel.to_lowercase();
    if dir {
        return ["logs", "crash-reports", "cache", ".mcmanager-runtime", "debug"].contains(&l.as_str());
    }
    let name = l.rsplit('/').next().unwrap_or("");
    name == "session.lock" || name.ends_with(".tmp") || name.ends_with(".part") || name.ends_with(".secret") || name.starts_with("playit")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    World,
    Mods,
    Configs,
    Server,
}

fn worlds<'a>(rels: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    rels.filter_map(|r| r.strip_suffix("/level.dat")).filter(|t| !t.contains('/')).map(str::to_owned).collect()
}

fn part(rel: &str, worlds: &BTreeSet<String>) -> Part {
    const EXT: &[&str] = &["properties", "json", "json5", "yml", "yaml", "toml", "txt", "cfg", "conf", "ini"];
    match rel.split_once('/') {
        Some((top, _)) if worlds.contains(top) => Part::World,
        Some((top, _)) => match top.to_lowercase().as_str() {
            "mods" | "plugins" => Part::Mods,
            "config" | "defaultconfigs" | "kubejs" => Part::Configs,
            _ => Part::Server,
        },
        None if rel.rsplit_once('.').is_some_and(|(_, e)| EXT.contains(&e.to_lowercase().as_str())) => Part::Configs,
        None => Part::Server,
    }
}

pub fn bytes(n: u64) -> String {
    const K: u64 = 1024;
    match n {
        0..K => format!("{n} {}", tr!("o")),
        K..0x10_0000 => format!("{} {}", n / K, tr!("Ko")),
        0x10_0000..0x4000_0000 => format!("{} {}", n >> 20, tr!("Mo")),
        _ => format!("{:.1} {}", n as f64 / 1_073_741_824.0, tr!("Go")),
    }
}

fn free_space(dir: &Path) -> Option<u64> {
    let real = std::fs::canonicalize(dir).ok()?;
    let real = PathBuf::from(real.to_string_lossy().trim_start_matches(r"\\?\").to_owned());
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks.iter().filter(|d| real.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len()).map(|d| d.available_space())
}

pub type Step = Arc<dyn Fn(String, Option<f32>) + Send + Sync>;

pub struct Store {
    root: RwLock<PathBuf>,
    /// Sur le même disque que les serveurs : copie à chaud et restauration.
    staging: PathBuf,
}

/// Dossier de travail effacé dans tous les cas, même en cas d'erreur.
struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = remove_dir(&self.0);
    }
}

pub struct Request {
    pub kind: Kind,
    pub label: String,
    pub note: String,
    pub scope: Scope,
}

impl Store {
    pub fn new(root: PathBuf, staging: PathBuf) -> Self {
        Self { root: RwLock::new(root), staging }
    }
    pub fn root(&self) -> PathBuf {
        self.root.read().unwrap().clone()
    }
    pub fn set_root(&self, p: PathBuf) {
        *self.root.write().unwrap() = p;
    }

    fn dir(&self, server: &str) -> Result<PathBuf> {
        let ok = (6..=40).contains(&server.len()) && server.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if ok { Ok(self.root().join(server)) } else { Err(Error::technical("identifiant de serveur invalide")) }
    }

    pub fn list(&self, server: &str) -> Result<Vec<Meta>> {
        let mut out: Vec<Meta> = std::fs::read_dir(self.dir(server)?)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| fs_safe::read_json(&e.path()).ok().flatten())
            .filter(|m: &Meta| m.server_id == server)
            .collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(out)
    }

    pub fn get(&self, server: &str, id: &str) -> Result<Meta> {
        let ok = (22..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit() || b"TZ-".contains(&b));
        let m = if ok { fs_safe::read_json::<Meta>(&self.dir(server)?.join(format!("{id}.json")))? } else { None };
        // Fiche trafiquée : le nom d'archive ne doit jamais mener hors du dossier.
        match m {
            Some(m) if m.server_id == server && m.id == id && fs_safe::safe_part(&m.file) => Ok(m),
            _ => bail!("Backup introuvable."; "Actualise la liste des backups ; le disque de backup est peut-être débranché."),
        }
    }

    pub fn update(&self, m: &Meta) -> Result<()> {
        fs_safe::write_json(&self.dir(&m.server_id)?.join(format!("{}.json", m.id)), m)
    }

    pub fn remove(&self, m: &Meta) -> Result<()> {
        if m.pinned {
            bail!("Ce backup est épinglé."; "Désépingle-le d'abord si tu veux vraiment le supprimer.");
        }
        let d = self.dir(&m.server_id)?;
        for f in [m.file.clone(), format!("{}.json", m.id)] {
            match std::fs::remove_file(d.join(f)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Serveur allumé : save-off, save-all confirmé, copie rapide, save-on (toujours), puis compression de la copie.
    pub async fn create(&self, cfg: &ServerConfig, req: Request, proc: Option<Arc<Proc>>, step: Step) -> Result<Meta> {
        let id = format!("{}-{}", now_iso().replace([':', '.'], "-"), random_hex(3));
        let dir = self.dir(&cfg.id)?;
        let exclude = move |rel: &str, d: bool| excluded(rel, d) || (req.scope == Scope::Configs && !d && part(rel, &BTreeSet::new()) != Part::Configs);
        let (root, src, out) = (self.root(), cfg.dir.clone(), dir.clone());
        tokio::task::spawn_blocking(move || {
            let need: u64 = walk(&src, &exclude, &mut |_| ())?.iter().map(|f| f.size).sum();
            if std::fs::create_dir_all(&root).is_err() {
                bail!("Le dossier de backup est introuvable ou inaccessible."; "Si c'est un disque externe, vérifie qu'il est bien branché, puis réessaie.");
            }
            if let Some(free) = free_space(&root)
                && free < need / 10 * 11 + (200 << 20)
            {
                bail!("Pas assez de place dans le dossier de backup ({0} libres, environ {1} nécessaires).", bytes(free), bytes(need); "Libère de la place, supprime d'anciens backups non épinglés ou choisis un autre dossier de backup.");
            }
            Ok(std::fs::create_dir_all(&out)?)
        })
        .await??;

        // Un backup de configuration ne touche pas au monde : pas besoin d'arrêter les sauvegardes du jeu.
        let live = proc.filter(|p| req.scope == Scope::Full && p.alive());
        let hot = live.is_some();
        let mut source = cfg.dir.clone();
        let mut work = None;
        if let Some(p) = live {
            let copy = self.staging.join(format!("backup-{id}"));
            work = Some(Work(copy.clone()));
            step(tr!("Sauvegarde du monde en cours (save-all)"), None);
            /// `save-on` quoi qu'il arrive, même si l'opération est interrompue : sinon le monde ne serait plus sauvegardé.
            struct SaveOn(Arc<Proc>);
            impl Drop for SaveOn {
                fn drop(&mut self) {
                    let _ = self.0.send("save-on");
                }
            }
            p.send("save-off")?;
            let _on = SaveOn(p.clone());
            let saved = p.wait_line(&WORLD_SAVED, Duration::from_secs(180));
            p.send("save-all flush")?;
            if !saved.await {
                bail!("Le serveur n'a pas confirmé la sauvegarde du monde."; "Réessaie le backup ; si ça recommence, arrête le serveur et fais un backup serveur éteint.");
            }
            step(tr!("Copie des fichiers"), None);
            let (from, to) = (cfg.dir.clone(), copy.clone());
            tokio::task::spawn_blocking(move || copy_dir(&from, &to, &excluded)).await??;
            source = copy;
        }

        let mut config = cfg.clone();
        // Jamais de secret ni de chemin de ce PC dans une archive que l'on peut donner.
        config.dir = PathBuf::new();
        config.discord = None;
        config.extra.remove("discord");
        let origin = Origin { id: cfg.id.clone(), name: cfg.name.clone(), kind: cfg.kind, mc_version: cfg.mc_version.clone(), loader_version: cfg.loader_version.clone(), java_major: cfg.java_major };
        let meta = tokio::task::spawn_blocking(move || {
            let _work = work;
            let files = walk(&source, &exclude, &mut |_| ())?;
            step(tr!("Calcul des empreintes"), None);
            let hashes = sha256_many(&files.iter().map(|f| f.abs.clone()).collect::<Vec<_>>())?;
            let list = files.iter().zip(hashes).map(|(f, sha256)| ManifestFile { p: f.rel.clone(), size: f.size, sha256 }).collect();
            let manifest = Manifest { format: 1, created_at: now_iso(), server: origin.clone(), config, files: list };
            let zip = dir.join(format!("{id}.zip"));
            let tmp = dir.join(format!("{id}.zip.part"));
            let done: Result<Meta> = (|| {
                archive::create(&files, &[(MANIFEST, &serde_json::to_vec(&manifest)?)], &tmp, &|r| step(tr!("Compression"), Some(r)))?;
                rename_retry(&tmp, &zip, 8)?;
                step(tr!("Vérification"), None);
                let meta = Meta {
                    server_id: origin.id.clone(),
                    server_name: origin.name.clone(),
                    created_at: manifest.created_at.clone(),
                    kind: req.kind,
                    label: req.label,
                    note: req.note,
                    pinned: false,
                    size_bytes: std::fs::metadata(&zip)?.len(),
                    sha256: sha256_file(&zip)?,
                    file_count: files.len(),
                    hot,
                    scope: req.scope,
                    server: origin,
                    file: format!("{id}.zip"),
                    extra: Map::new(),
                    id,
                };
                fs_safe::write_json(&dir.join(format!("{}.json", meta.id)), &meta)?;
                Ok(meta)
            })();
            if done.is_err() {
                let _ = std::fs::remove_file(&tmp);
                let _ = std::fs::remove_file(&zip);
            }
            done
        })
        .await??;
        Ok(meta)
    }

    fn zip_of(&self, m: &Meta) -> Result<PathBuf> {
        let p = self.dir(&m.server_id)?.join(&m.file);
        if p.is_file() { Ok(p) } else { bail!("Fichier de backup introuvable."; "Si le backup est sur un disque externe, branche-le puis réessaie.") }
    }

    /// Empreinte de l'archive, puis de chaque fichier dedans. Renvoie le nombre de fichiers contrôlés.
    pub fn verify(&self, m: &Meta) -> Result<usize> {
        let zip = self.zip_of(m)?;
        if sha256_file(&zip)? != m.sha256 {
            bail!("L'archive a été modifiée ou abîmée depuis sa création (empreinte différente)."; "Choisis un autre backup.");
        }
        let mut want: HashMap<String, String> = manifest(&zip)?.files.into_iter().map(|f| (f.p, f.sha256)).collect();
        let total = want.len();
        let mut z = archive::open(&zip)?;
        for i in 0..z.len() {
            let mut e = z.by_index(i).map_err(Error::technical)?;
            let name = e.name().map_err(Error::technical)?.into_owned();
            if name == MANIFEST || e.is_dir() {
                continue;
            }
            let mut h = sha2::Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            while let n @ 1.. = e.read(&mut buf)? {
                h.update(&buf[..n]);
            }
            if want.remove(&name) != Some(lc_coeur::code::hex(&h.finalize())) {
                bail!("Backup abîmé : {0}", tr!("fichier altéré : {0}", name); "Choisis un autre backup.");
            }
        }
        if !want.is_empty() {
            bail!("Des fichiers manquent dans l'archive."; "Choisis un autre backup.");
        }
        Ok(total)
    }

    /// Extraction protégée dans un dossier temporaire, chaque fichier comparé au manifeste.
    fn unpack(&self, m: &Meta, step: &Step) -> Result<(Work, Manifest, Vec<Entry>)> {
        let zip = self.zip_of(m)?;
        step(tr!("Vérification de l'archive"), None);
        let untouched = || tr!("Choisis un autre backup. Ton serveur actuel n'a pas été touché.");
        if sha256_file(&zip)? != m.sha256 {
            return Err(Error::new(tr!("Restauration annulée : l'archive est abîmée ou a été modifiée."), untouched()));
        }
        let man = manifest(&zip)?;
        if man.format != 1 || man.server.id != m.server_id {
            bail!("Ce backup ne correspond pas à ce serveur."; "Choisis un backup de ce serveur.");
        }
        let work = Work(self.staging.join(format!("restore-{}", m.id)));
        remove_dir(&work.0)?;
        archive::extract(&zip, &work.0, &archive::LIMITS, &|r| step(tr!("Extraction"), Some(r)))?;
        remove_dir(&work.0.join("__backup__"))?;
        step(tr!("Vérification des fichiers"), None);
        let files = walk(&work.0, &|_, _| false, &mut |_| ())?;
        let hashes = sha256_many(&files.iter().map(|f| f.abs.clone()).collect::<Vec<_>>())?;
        let want: HashMap<&str, &str> = man.files.iter().map(|f| (f.p.as_str(), f.sha256.as_str())).collect();
        if files.len() != want.len() || files.iter().zip(&hashes).any(|(f, h)| want.get(f.rel.as_str()) != Some(&h.as_str())) {
            return Err(Error::new(tr!("Restauration annulée : un fichier du backup est abîmé."), untouched()));
        }
        Ok((work, man, files))
    }

    /// Serveur arrêté, état actuel déjà sauvegardé par l'appelant. L'ancien dossier n'est supprimé qu'une fois le nouveau en place.
    pub fn restore(&self, m: &Meta, target: &Path, step: &Step) -> Result<ServerConfig> {
        let (work, man, _) = self.unpack(m, step)?;
        step(tr!("Remplacement des fichiers"), None);
        let old = fs_safe::sibling(target, &format!("avant-restauration-{}", random_hex(3)));
        let had = target.exists();
        if had {
            rename_retry(target, &old, 8)?;
        }
        if let Err(e) = rename_retry(&work.0, target, 8) {
            if had {
                rename_retry(&old, target, 8)?;
            }
            return Err(e.into());
        }
        if had {
            remove_dir(&old)?;
        }
        Ok(man.config)
    }

    /// Seules les catégories choisies sont remplacées. Renvoie le nombre de fichiers remis.
    pub fn restore_parts(&self, m: &Meta, target: &Path, parts: &[Part], step: &Step) -> Result<usize> {
        let (_work, _, files) = self.unpack(m, step)?;
        step(tr!("Remplacement des fichiers"), None);
        let then = worlds(files.iter().map(|f| f.rel.as_str()));
        let current = walk(target, &excluded, &mut |_| ())?;
        let mut all = worlds(current.iter().map(|f| f.rel.as_str()));
        all.extend(then.iter().cloned());
        for f in current.iter().filter(|f| parts.contains(&part(&f.rel, &all))) {
            std::fs::remove_file(&f.abs)?;
        }
        let mut n = 0;
        for f in files.iter().filter(|f| parts.contains(&part(&f.rel, &then))) {
            let to = join_rel(target, &f.rel);
            std::fs::create_dir_all(to.parent().expect("fichier dans un dossier"))?;
            std::fs::copy(&f.abs, &to)?;
            n += 1;
        }
        Ok(n)
    }
}

fn manifest(zip: &Path) -> Result<Manifest> {
    let Some(s) = archive::read_text(zip, MANIFEST, 100 << 20)? else {
        bail!("Ce backup n'a pas de manifeste : il n'a pas été créé par cette application."; "Choisis un autre backup.")
    };
    serde_json::from_str(&s).map_err(|_| err!("Ce backup ne correspond pas à ce serveur."; "Choisis un backup de ce serveur."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories() {
        let w = worlds(["world/level.dat", "world/region/r.mca", "a/b/level.dat"].into_iter());
        assert_eq!(w.iter().collect::<Vec<_>>(), ["world"]);
        for (f, p) in [("world/x", Part::World), ("plugins/a.jar", Part::Mods), ("Config/a.toml", Part::Configs), ("ops.json", Part::Configs), ("server.jar", Part::Server), ("libraries/x.json", Part::Server)] {
            assert_eq!(part(f, &w), p, "{f}");
        }
        assert!(excluded("logs", true) && excluded("world/session.lock", false) && excluded("config/playit.toml", false) && !excluded("world/logs", true));
    }
}
