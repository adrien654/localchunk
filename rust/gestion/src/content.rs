//! Mods et plugins de Modrinth : recherche, version compatible, téléchargement vérifié (SHA-512), diagnostic d'un plantage.
use crate::download::{self, Algo, Hash, Hasher, json, post};
use crate::fs_safe;
use crate::model::{HybridKind, ServerConfig, ServerType};
use crate::text::Result;
use crate::{archive, bail, tr};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const API: &str = "https://api.modrinth.com/v2";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Mod,
    Plugin,
}

impl Kind {
    pub fn dir(self) -> &'static str {
        if self == Self::Mod { "mods" } else { "plugins" }
    }
}

/// Où ce contenu doit être installé.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Server,
    Both,
    Optional,
    Unknown,
}

fn side(kind: Kind, client: Option<&str>) -> Side {
    match (kind, client) {
        // Certains plugins demandent AUSSI un mod chez les joueurs (chat vocal) : dans le doute, « à vérifier ».
        (Kind::Plugin, Some("required")) => Side::Unknown,
        (Kind::Plugin, _) => Side::Server,
        (_, Some("required")) => Side::Both,
        (_, Some("optional")) => Side::Optional,
        (_, Some("unsupported")) => Side::Server,
        _ => Side::Unknown,
    }
}

/// Serveur visé : type, version, et ce qu'on y installe.
#[derive(Clone, Debug)]
pub struct Target {
    pub server: ServerType,
    pub mc: String,
    pub kind: Kind,
    pub hybrid: Option<HybridKind>,
}

impl Target {
    /// `kind` = None : le contenu naturel du serveur. Un hybride accepte mods et plugins.
    pub fn of(cfg: &ServerConfig, kind: Option<Kind>) -> Result<Self> {
        let native = if cfg.kind.plugins() { Some(Kind::Plugin) } else if cfg.kind.mods() { Some(Kind::Mod) } else { None };
        let Some(k) = kind.or(native) else { bail!("Ce type de serveur n'accepte ni mods ni plugins."; "Passe sur Paper pour utiliser des plugins.") };
        if Some(k) != native && !(k == Kind::Plugin && cfg.hybrid.is_some()) {
            bail!("Ce serveur n'accepte pas ce type de contenu."; "Active les plugins (serveur hybride) dans l'onglet Plugins.");
        }
        Ok(Self { server: cfg.kind, mc: cfg.mc_version.clone(), kind: k, hybrid: cfg.hybrid.as_ref().map(|h| h.kind) })
    }

    fn loaders(&self) -> &'static [&'static str] {
        match (self.kind, self.server) {
            // Youer implémente l'API Paper ; Arclight l'API Bukkit/Spigot.
            (Kind::Plugin, s) if s.mods() => if self.hybrid == Some(HybridKind::Youer) { &["paper", "spigot", "bukkit"] } else { &["spigot", "bukkit"] },
            (_, ServerType::Paper) => &["paper", "spigot", "bukkit"],
            (_, ServerType::Purpur) => &["purpur", "paper", "spigot", "bukkit"],
            (_, ServerType::Fabric) => &["fabric"],
            (_, ServerType::Forge) => &["forge"],
            (_, ServerType::Neoforge) => &["neoforge"],
            _ => &[],
        }
    }
}

pub fn valid_id(s: &str) -> bool {
    (2..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn valid_file(n: &str) -> bool {
    let stem = n.strip_suffix(".disabled").unwrap_or(n).strip_suffix(".jar");
    stem.is_some_and(|s| (1..=120).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._+()[]-".contains(&b)) && !s.contains("..")) && fs_safe::safe_part(n)
}

fn cut(v: &Value, n: usize) -> String {
    v.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(n).collect()
}

fn query(base: &str, q: &[(&str, String)]) -> String {
    url::Url::parse_with_params(base, q).expect("adresse constante").into()
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub side: Side,
}

pub async fn search(t: &Target, text: &str, offset: usize) -> Result<(Vec<Hit>, u64)> {
    let mut facets = vec![t.loaders().iter().map(|l| format!("categories:{l}")).collect::<Vec<_>>(), vec![format!("versions:{}", t.mc)]];
    if t.kind == Kind::Mod { facets.push(vec!["project_type:mod".into()]); }
    let text: String = text.trim().chars().take(100).collect();
    let index = if text.is_empty() { "downloads" } else { "relevance" };
    let r: Value = json(&query(&format!("{API}/search"), &[("query", text), ("limit", "20".into()), ("offset", offset.min(1000).to_string()), ("index", index.into()), ("facets", json!(facets).to_string())])).await?;
    let one = |h: &Value| Hit { id: cut(&h["project_id"], 64), title: cut(&h["title"], 100), description: cut(&h["description"], 300), author: cut(&h["author"], 60), downloads: h["downloads"].as_u64().unwrap_or(0), side: side(t.kind, h["client_side"].as_str()) };
    Ok((r["hits"].as_array().into_iter().flatten().map(one).filter(|h| valid_id(&h.id)).collect(), r["total_hits"].as_u64().unwrap_or(0)))
}

#[derive(Deserialize, Clone)]
struct ApiVersion {
    project_id: String,
    version_number: String,
    version_type: String,
    #[serde(default)]
    dependencies: Vec<ApiDep>,
    files: Vec<ApiFile>,
}
#[derive(Deserialize, Clone)]
struct ApiDep {
    project_id: Option<String>,
    dependency_type: String,
}
#[derive(Deserialize, Clone)]
struct ApiFile {
    url: String,
    filename: String,
    #[serde(default)]
    primary: bool,
    size: u64,
    hashes: HashMap<String, String>,
}

impl ApiVersion {
    /// Fichier principal, si son nom et son empreinte ont la forme attendue.
    fn file(&self) -> Option<(&ApiFile, Hash)> {
        let f = self.files.iter().find(|f| f.primary).or(self.files.first())?;
        let h = Hash::new(Algo::Sha512, f.hashes.get("sha512")?)?;
        (valid_file(&f.filename) && f.filename.ends_with(".jar")).then_some((f, h))
    }
}

#[derive(Clone, Debug)]
pub struct Choice {
    pub project: String,
    pub title: String,
    pub version: String,
    pub alpha: bool,
    pub file: String,
    url: String,
    hash: Hash,
    pub size: u64,
    pub side: Side,
    pub needs: Vec<String>,
    pub refuses: Vec<String>,
    pub downloads: Option<u64>,
    pub updated: Option<String>,
}

/// Meilleure version compatible : stable, sinon bêta, sinon alpha (avec avertissement).
pub async fn choose(t: &Target, project: &str) -> Result<Choice> {
    if !valid_id(project) {
        bail!("Projet invalide."; "Choisis un projet dans la liste.");
    }
    let url = query(&format!("{API}/project/{project}/version"), &[("loaders", json!(t.loaders()).to_string()), ("game_versions", json!([t.mc]).to_string()), ("include_changelog", "false".into())]);
    let info = format!("{API}/project/{project}");
    let (versions, p): (Vec<ApiVersion>, Value) = futures_util::try_join!(json(&url), json(&info))?;
    let title = cut(&p["title"], 100);
    let Some(v) = ["release", "beta"].iter().find_map(|k| versions.iter().find(|v| v.version_type == *k)).or(versions.first()) else {
        bail!("« {0} » n'a pas de version pour {1} et ce type de serveur.", title, t.mc; "Choisis une autre version de Minecraft ou un autre mod/plugin.")
    };
    let Some((f, hash)) = v.file() else { bail!("Fichier de version inattendu sur Modrinth."; "Choisis une autre version.") };
    let deps = |k: &str| v.dependencies.iter().filter(|d| d.dependency_type == k).filter_map(|d| d.project_id.clone()).filter(|i| valid_id(i)).collect();
    Ok(Choice {
        project: cut(&p["id"], 64), title, version: v.version_number.chars().take(60).collect(), alpha: v.version_type == "alpha", file: f.filename.clone(), url: f.url.clone(), hash, size: f.size,
        side: side(t.kind, p["client_side"].as_str()), needs: deps("required"), refuses: deps("incompatible"), downloads: p["downloads"].as_u64(), updated: p["updated"].as_str().map(str::to_owned),
    })
}

/// Refuse d'écraser un fichier existant.
pub async fn fetch(server: &Path, t: &Target, c: &Choice, progress: download::Progress<'_>) -> Result<PathBuf> {
    let dest = server.join(t.kind.dir()).join(&c.file);
    if dest.exists() || fs_safe::sibling(&dest, "disabled").exists() {
        bail!("« {0} » est déjà installé.", c.file; "Utilise « Mettre à jour » ou supprime l'ancien fichier.");
    }
    download::file(&c.url, &dest, &c.hash, Some(c.size), progress).await?;
    Ok(dest)
}

/// Signaux de prudence, pas une garantie : popularité, activité, stabilité.
pub fn risks(c: &Choice) -> Vec<String> {
    let mut out = vec![];
    if let Some(n) = c.downloads.filter(|n| *n < 5000) {
        out.push(tr!("« {0} » est très peu utilisé ({1} téléchargements) : moins de personnes ont pu repérer un problème.", c.title, n));
    }
    let days = c.updated.as_deref().and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok()).map(|d| (chrono::Utc::now() - d.to_utc()).num_days());
    if let Some(d) = days.filter(|d| *d > 540) {
        out.push(tr!("« {0} » n'a plus été mis à jour depuis {1} an(s) : il est peut-être abandonné.", c.title, d / 365));
    }
    if c.alpha { out.push(tr!("« {0} » : version alpha (expérimentale), risque de bugs ou de plantages.", c.title)); }
    out
}

// ---------------------------------------------------------------------------
// Contenu installé
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct Installed {
    pub file: String,
    pub enabled: bool,
    pub size: u64,
    sha1: String,
    /// Identifiant et nom lus dans le jar.
    pub id: Option<String>,
    pub name: Option<String>,
    pub project: Option<String>,
    pub version: Option<String>,
    pub side: Side,
    pub update: Option<Choice>,
}

impl Installed {
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.file)
    }
}

fn identity(jar: &Path) -> (Option<String>, Option<String>) {
    const MAX: u64 = 512 << 10;
    let read = |n: &str| archive::read_text(jar, n, MAX).ok().flatten();
    let clean = |s: &str| Some(s.trim().chars().filter(|c| !c.is_control()).take(80).collect::<String>()).filter(|s| !s.is_empty());
    if let Some(j) = read("fabric.mod.json").and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        return (j["id"].as_str().and_then(clean), j["name"].as_str().and_then(clean));
    }
    if let Some(t) = read("META-INF/neoforge.mods.toml").or_else(|| read("META-INF/mods.toml")) {
        let get = |k: &str| t.lines().find_map(|l| l.trim().strip_prefix(k)?.trim_start().strip_prefix('=')?.trim().trim_start_matches('"').split('"').next().and_then(clean));
        return (get("modId"), get("displayName"));
    }
    let n = read("paper-plugin.yml").or_else(|| read("plugin.yml")).and_then(|t| t.lines().find_map(|l| l.strip_prefix("name:").and_then(|v| clean(v.trim().trim_matches(['"', '\''])))));
    (n.clone(), n)
}

fn sha1(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let (mut h, mut b) = (Hasher::new(Algo::Sha1), vec![0u8; 128 << 10]);
    while let n @ 1.. = f.read(&mut b)? { h.update(&b[..n]); }
    Ok(h.hex())
}

fn local(dir: &Path, kind: Kind, hashes: bool) -> Vec<Installed> {
    let mut out: Vec<Installed> = std::fs::read_dir(dir.join(kind.dir()))
        .into_iter().flatten().flatten().take(1000)
        .filter_map(|e| {
            let file = e.file_name().into_string().ok()?;
            let low = file.to_lowercase();
            let m = std::fs::symlink_metadata(e.path()).ok()?;
            if !m.is_file() || fs_safe::is_link(&m) || !(low.ends_with(".jar") || low.ends_with(".jar.disabled")) { return None; }
            let (id, name) = identity(&e.path());
            let sha1 = if hashes { sha1(&e.path()).ok()? } else { String::new() };
            Some(Installed { enabled: !low.ends_with(".disabled"), size: m.len(), file, sha1, id, name, project: None, version: None, side: if kind == Kind::Plugin { Side::Server } else { Side::Unknown }, update: None })
        })
        .collect();
    out.sort_by_key(|i| i.label().to_lowercase());
    out
}

/// Contenu installé, reconnu par son empreinte. Sans réseau, la liste reste utilisable.
pub async fn installed(dir: &Path, t: &Target, updates: bool) -> Result<Vec<Installed>> {
    let (d, k) = (dir.to_owned(), t.kind);
    let mut out = tokio::task::spawn_blocking(move || local(&d, k, true)).await?;
    let hashes: Vec<&str> = out.iter().map(|o| o.sha1.as_str()).collect();
    if hashes.is_empty() { return Ok(out); }
    let known: HashMap<String, ApiVersion> = post(&format!("{API}/version_files"), &json!({ "hashes": hashes, "algorithm": "sha1" })).await.unwrap_or_default();
    let mut ids: Vec<&str> = known.values().map(|v| v.project_id.as_str()).filter(|i| valid_id(i)).collect();
    ids.sort_unstable();
    ids.dedup();
    let projects: Vec<Value> = if ids.is_empty() { vec![] } else { json(&query(&format!("{API}/projects"), &[("ids", json!(ids).to_string())])).await.unwrap_or_default() };
    let new: HashMap<String, ApiVersion> = if updates && !known.is_empty() {
        post(&format!("{API}/version_files/update"), &json!({ "hashes": hashes, "algorithm": "sha1", "loaders": t.loaders(), "game_versions": [t.mc] })).await.unwrap_or_default()
    } else { HashMap::new() };
    for o in &mut out {
        let Some(v) = known.get(&o.sha1) else { continue };
        if let Some(p) = projects.iter().find(|p| p["id"] == v.project_id.as_str()) {
            o.name = Some(cut(&p["title"], 100));
            o.side = side(t.kind, p["client_side"].as_str());
        }
        o.project = Some(v.project_id.clone());
        o.version = Some(v.version_number.chars().take(60).collect());
        if let Some(n) = new.get(&o.sha1).filter(|n| n.project_id == v.project_id)
            && let Some((f, hash)) = n.file()
            && f.hashes.get("sha1") != Some(&o.sha1)
        {
            o.update = Some(Choice { project: n.project_id.clone(), title: o.label().into(), version: n.version_number.chars().take(60).collect(), alpha: n.version_type == "alpha", file: f.filename.clone(), url: f.url.clone(), hash, size: f.size, side: o.side, needs: vec![], refuses: vec![], downloads: None, updated: None });
        }
    }
    Ok(out)
}

/// Noms lus dans les jars seulement, sans réseau.
pub fn names(cfg: &ServerConfig) -> Vec<Installed> {
    cfg.content_dir().map(|d| local(&cfg.dir, if d == "mods" { Kind::Mod } else { Kind::Plugin }, false)).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Plantage : quel mod ou plugin est probablement en cause ?
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suspect {
    pub file: String,
    pub label: String,
    pub evidence: String,
}

pub fn suspects(lines: &[String], cfg: &ServerConfig) -> Vec<Suspect> {
    blame(lines, &names(cfg))
}

fn blame(lines: &[String], items: &[Installed]) -> Vec<Suspect> {
    const BAD: &[&str] = &["error", "exception", "failed", "crash", "could not", "incompatible", "requires", "caused by", "mixin"];
    let lines: Vec<(String, &String)> = lines[lines.len().saturating_sub(600)..].iter().map(|l| (l.to_lowercase(), l)).collect();
    let hit = |i: &Installed| {
        let keys: Vec<String> = [i.id.clone(), i.name.clone(), Some(i.file.trim_end_matches(".jar").to_owned())].into_iter().flatten().filter(|k| k.chars().count() >= 3).map(|k| k.to_lowercase()).collect();
        let found = |l: &str| keys.iter().any(|k| l.contains(k.as_str()) && (BAD.iter().any(|b| l.contains(b)) || l.contains(&format!("mods/{k}")) || l.contains(&format!("plugins/{k}"))));
        lines.iter().find(|(l, _)| found(l)).map(|(_, l)| Suspect { file: i.file.clone(), label: i.label().into(), evidence: l.chars().take(240).collect() })
    };
    items.iter().filter(|i| i.enabled).filter_map(hit).take(5).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_de_fichiers() {
        assert!(valid_file("fabric-api-0.100.0+1.21.jar") && valid_file("A b (1) [x].jar.disabled"));
        for bad in ["../a.jar", "a/b.jar", "a.jar.exe", ".jar", "a..b.jar", "é.jar", "con.jar", "a\\b.jar", "a.exe", &format!("{}.jar", "a".repeat(121))] {
            assert!(!valid_file(bad), "{bad}");
        }
    }

    #[test]
    fn coupable_probable() {
        let i = |f: &str, id: &str| Installed { file: f.into(), enabled: true, size: 0, sha1: String::new(), id: Some(id.into()), name: None, project: None, version: None, side: Side::Unknown, update: None };
        let logs = ["[main/INFO]: Loading sodium 1.0", "[main/ERROR]: Mixin apply failed badmod.mixins.json"].map(str::to_owned);
        let s = blame(&logs, &[i("sodium.jar", "sodium"), i("bad-1.jar", "badmod")]);
        assert_eq!(s.iter().map(|s| s.file.as_str()).collect::<Vec<_>>(), ["bad-1.jar"]);
    }
}
