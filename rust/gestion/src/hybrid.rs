//! Serveurs hybrides (mods et plugins ensemble) : Arclight et Youer. Sans empreinte officielle, refusés.
use crate::download::{Algo, Hash, json};
use crate::model::{HybridKind, ServerType};
use crate::text::Result;
use crate::versions::{check, compare};
use crate::yaml::{self, Value as Y};
use crate::{bail, tr};
use serde_json::Value;
use std::path::Path;

const ARCLIGHT: &str = "https://api.github.com/repos/IzzelAliz/Arclight/releases?per_page=40";
const YOUER: &str = "https://api.mohistmc.com/project/youer";

#[derive(Clone, Debug)]
pub struct Build {
    /// Identifie exactement cette version : « arclight:… » ou « youer:… ».
    pub key: String,
    pub kind: HybridKind,
    pub version: String,
    pub url: String,
    pub hash: Hash,
    pub size: Option<u64>,
    pub stable: bool,
}

impl Build {
    pub fn name(&self) -> &'static str {
        name(self.kind)
    }
}

pub fn name(k: HybridKind) -> &'static str {
    if k == HybridKind::Arclight { "Arclight" } else { "Youer" }
}

/// Un choix possible, ou l'explication de son absence.
pub type Offer = std::result::Result<Build, (HybridKind, String)>;

pub async fn offers(kind: ServerType, mc: &str) -> Result<Vec<Offer>> {
    check(mc)?;
    if !kind.mods() { return Ok(vec![]); }
    let mut out = vec![arclight(kind, mc).await];
    if kind == ServerType::Neoforge { out.push(youer(mc).await); }
    Ok(out)
}

async fn arclight(kind: ServerType, mc: &str) -> Offer {
    let no = |m: String| Err((HybridKind::Arclight, m));
    let Ok(releases) = json::<Vec<Value>>(ARCLIGHT).await else { return no(tr!("Impossible de joindre GitHub pour lister les versions d'Arclight.")) };
    let (mut found, mut other, mut unsigned): (Vec<Build>, Vec<String>, bool) = (vec![], vec![], false);
    for r in &releases {
        for a in r["assets"].as_array().into_iter().flatten() {
            let n = a["name"].as_str().unwrap_or("");
            let Some((m, v)) = n.strip_prefix(&format!("arclight-{}-", kind.id())).and_then(|x| x.strip_suffix(".jar")).and_then(|x| x.split_once('-')) else { continue };
            if check(m).is_err() || check(v).is_err() { continue; }
            let hash = a["digest"].as_str().and_then(|d| Hash::new(Algo::Sha256, d.strip_prefix("sha256:")?));
            let url = a["browser_download_url"].as_str().filter(|u| u.starts_with("https://github.com/IzzelAliz/Arclight/releases/download/"));
            let (Some(hash), Some(url)) = (hash, url) else { unsigned |= m == mc; continue };
            if m == mc {
                found.push(Build { key: format!("arclight:{v}"), kind: HybridKind::Arclight, version: v.into(), url: url.into(), hash, size: a["size"].as_u64(), stable: r["prerelease"] == false });
            } else if !other.iter().any(|o| o == m) {
                other.push(m.into());
            }
        }
    }
    let best = found.iter().position(|b| b.stable).unwrap_or(0);
    if !found.is_empty() { return Ok(found.swap_remove(best)); }
    other.sort_by(|a, b| compare(b, a));
    let mut m = tr!("Arclight ne publie pas de version pour {0} + Minecraft {1}.", kind.label(), mc);
    m += &if other.is_empty() { tr!(" Arclight ne prend plus en charge {0} dans ses versions récentes.", kind.label()) } else { tr!(" Versions disponibles pour {0} : {1}.", kind.label(), other.join(", ")) };
    if unsigned { m += &tr!(" (Une ancienne version existe, mais sans empreinte officielle : refusée par sécurité.)"); }
    no(m)
}

async fn youer(mc: &str) -> Offer {
    let get = async {
        let v: Vec<Value> = json(&format!("{YOUER}/versions")).await?;
        if !v.iter().any(|v| v["name"] == mc) { return Ok(None); }
        let b: Vec<Value> = json(&format!("{YOUER}/{mc}/builds")).await?;
        Ok::<_, crate::text::Error>(b.iter().find_map(|b| {
            let (id, hash) = (b["id"].as_u64()?, Hash::new(Algo::Sha256, b["file_sha256"].as_str()?)?);
            Some(Build { key: format!("youer:{id}"), kind: HybridKind::Youer, version: format!("build {id}"), url: format!("{YOUER}/{mc}/builds/{id}/download"), hash, size: None, stable: false })
        }))
    };
    match get.await {
        Ok(Some(b)) => Ok(b),
        Ok(None) => Err((HybridKind::Youer, tr!("Youer n'existe pas pour Minecraft {0} (versions disponibles sur mohistmc.com).", mc))),
        Err(_) => Err((HybridKind::Youer, tr!("Impossible de joindre mohistmc.com pour lister les versions de Youer."))),
    }
}

/// Retrouve exactement la version choisie.
pub async fn resolve(kind: ServerType, mc: &str, key: &str) -> Result<Build> {
    match offers(kind, mc).await?.into_iter().flatten().find(|b| b.key == key) {
        Some(b) => Ok(b),
        None => bail!("Cette version hybride n'est plus disponible."; "Actualise la liste des options."),
    }
}

/// Youer : ni contact extérieur, ni fonction IA. Réimposé à chaque démarrage.
pub fn harden_youer(dir: &Path) -> Result<()> {
    let f = dir.join("youer-config/youer.yml");
    let Some(y) = yaml::read(&f) else { return Ok(()) };
    let mut v: Vec<(&[&str], Y)> = vec![(&["youer", "check_update"], Y::Bool(false))];
    if !y["deepseek"]["enable"].is_badvalue() { v.push((&["deepseek", "enable"], Y::Bool(false))); }
    yaml::edit(&f, &v)
}
