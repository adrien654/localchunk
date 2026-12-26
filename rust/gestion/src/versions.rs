//! Quelles versions existent, et pour chacune : quoi télécharger, avec quelle empreinte et quel Java.
use crate::download::{Algo, Hash, json, text};
use crate::model::ServerType;
use crate::text::Result;
use crate::{bail, err, tr};
use serde::Deserialize;
use serde_json::Value;
use sha1::Digest;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MOJANG: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const PAPER: &str = "https://fill.papermc.io/v3/projects/paper";
const PURPUR: &str = "https://api.purpurmc.org/v2/purpur";
const FABRIC: &str = "https://meta.fabricmc.net/v2";
const FORGE_PROMOS: &str = "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const FORGE: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEOFORGE: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
const FABRIC_MAIN: &str = "net.fabricmc.loader.impl.launch.knot.KnotServer";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionOption {
    pub id: String,
    pub stable: bool,
    pub note: Option<String>,
}

fn stable(id: impl Into<String>) -> VersionOption {
    VersionOption { id: id.into(), stable: true, note: None }
}

#[derive(Clone, Debug)]
pub struct Artifact {
    pub url: String,
    /// Chemin dans le dossier du serveur.
    pub file: String,
    pub hash: Hash,
    pub size: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct FabricLaunch {
    pub jvm: Vec<String>,
    pub classpath: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Install {
    pub kind: ServerType,
    pub mc: String,
    pub loader: Option<String>,
    pub java: u32,
    /// Forge et NeoForge : le premier fichier est l'installeur officiel, à exécuter.
    pub installer: bool,
    pub artifacts: Vec<Artifact>,
    pub warnings: Vec<String>,
    pub fabric: Option<FabricLaunch>,
}

pub fn compare(a: &str, b: &str) -> Ordering {
    let split = |s: &str| s.split(['.', '-', '+']).map(str::to_owned).collect::<Vec<_>>();
    let (a, b) = (split(a), split(b));
    for i in 0..a.len().max(b.len()) {
        let (Some(x), Some(y)) = (a.get(i), b.get(i)) else { return a.len().cmp(&b.len()) };
        let o = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(n), Ok(m)) => n.cmp(&m),
            _ => x.cmp(y),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

pub fn at_least(mc: &str, min: &str) -> bool {
    compare(mc, min) != Ordering::Less
}

/// Un numéro de version entre dans des adresses et des chemins : forme stricte.
pub fn check(v: &str) -> Result<()> {
    let ok = (1..=64).contains(&v.len()) && v.as_bytes()[0].is_ascii_alphanumeric() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b)) && !v.contains("..");
    if ok { Ok(()) } else { bail!("Version invalide."; "Choisis une version dans la liste.") }
}

/// Réponse gardée dix minutes : changer d'étape dans l'assistant ne relance pas les mêmes requêtes.
async fn cached(url: &str) -> Result<String> {
    static CACHE: Mutex<BTreeMap<String, (Instant, String)>> = Mutex::new(BTreeMap::new());
    let hit = CACHE.lock().unwrap().get(url).filter(|(t, _)| t.elapsed() < Duration::from_secs(600)).map(|(_, s)| s.clone());
    if let Some(s) = hit {
        return Ok(s);
    }
    let s = text(url, crate::download::TEXT_LIMIT).await?;
    CACHE.lock().unwrap().insert(url.into(), (Instant::now(), s.clone()));
    Ok(s)
}

async fn cached_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
    serde_json::from_str(&cached(url).await?).map_err(|_| err!("Réponse illisible de la source officielle."; "Réessaie plus tard."))
}

#[derive(Deserialize)]
struct Manifest {
    latest: Latest,
    versions: Vec<ManifestEntry>,
}
#[derive(Deserialize)]
struct Latest {
    release: String,
}
#[derive(Deserialize)]
struct ManifestEntry {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
    sha1: String,
}

/// Fiche d'une version, vérifiée avec l'empreinte donnée par le manifeste de Mojang.
async fn mojang(mc: &str) -> Result<Value> {
    check(mc)?;
    let m: Manifest = cached_json(MOJANG).await?;
    let Some(e) = m.versions.into_iter().find(|v| v.id == mc) else {
        bail!("La version Minecraft {0} n'existe pas chez Mojang.", mc; "Choisis une version dans la liste.")
    };
    let raw = cached(&e.url).await?;
    if lc_coeur::code::hex(&sha1::Sha1::digest(raw.as_bytes())) != e.sha1.to_ascii_lowercase() {
        bail!("Les informations de version Mojang sont corrompues."; "Réessaie plus tard.");
    }
    Ok(serde_json::from_str(&raw)?)
}

async fn java_for(mc: &str) -> Result<u32> {
    Ok(mojang(mc).await?["javaVersion"]["majorVersion"].as_u64().and_then(|v| v.try_into().ok()).unwrap_or(8))
}

pub async fn mojang_server(mc: &str) -> Result<Artifact> {
    let v = mojang(mc).await?;
    let s = &v["downloads"]["server"];
    let (Some(url), Some(hash)) = (s["url"].as_str(), s["sha1"].as_str().and_then(|h| Hash::new(Algo::Sha1, h))) else {
        bail!("Mojang ne fournit pas de serveur pour la version {0}.", mc; "Choisis une version plus récente.")
    };
    Ok(Artifact { url: url.into(), file: "server.jar".into(), hash, size: s["size"].as_u64() })
}

fn newest_first(mut v: Vec<VersionOption>) -> Vec<VersionOption> {
    v.sort_by(|a, b| compare(&b.id, &a.id));
    v
}

pub async fn list_minecraft(kind: ServerType) -> Result<Vec<VersionOption>> {
    Ok(match kind {
        ServerType::Vanilla => cached_json::<Manifest>(MOJANG).await?.versions.into_iter().filter(|v| v.kind == "release").map(|v| stable(v.id)).collect(),
        ServerType::Paper => {
            let p: Value = cached_json(PAPER).await?;
            let all = p["versions"].as_object().into_iter().flat_map(|o| o.values()).filter_map(Value::as_array).flatten().filter_map(Value::as_str);
            newest_first(all.filter(|v| !v.contains('-')).map(stable).collect())
        }
        ServerType::Purpur => {
            let p: Value = cached_json(PURPUR).await?;
            let mut l = newest_first(p["versions"].as_array().into_iter().flatten().filter_map(Value::as_str).map(stable).collect());
            // Purpur suit Paper avec du retard : dit clairement, au lieu de laisser croire à une panne.
            if let (Some(first), Ok(m)) = (l.first_mut(), cached_json::<Manifest>(MOJANG).await)
                && compare(&m.latest.release, &first.id) == Ordering::Greater
            {
                first.note = Some(tr!("Purpur n'est pas encore sorti pour {0}", m.latest.release));
            }
            l
        }
        ServerType::Fabric => {
            let g: Vec<Value> = cached_json(&format!("{FABRIC}/versions/game")).await?;
            g.iter().filter(|v| v["stable"] == true).filter_map(|v| v["version"].as_str()).map(stable).collect()
        }
        // Forge 1.17 et plus : avant, le lancement se faisait autrement.
        ServerType::Forge => {
            let p: Value = cached_json(FORGE_PROMOS).await?;
            let mut l: Vec<VersionOption> = p["promos"].as_object().into_iter().flat_map(|o| o.keys()).filter_map(|k| k.rsplit_once('-')).map(|(mc, _)| mc).filter(|mc| at_least(mc, "1.17")).map(stable).collect();
            l = newest_first(l);
            l.dedup();
            l
        }
        ServerType::Neoforge => {
            let mut m: BTreeMap<String, bool> = BTreeMap::new();
            for v in maven(NEOFORGE).await? {
                if let Some(mc) = neoforge_mc(&v) {
                    *m.entry(mc).or_default() |= !v.contains('-');
                }
            }
            newest_first(m.into_iter().map(|(id, ok)| VersionOption { id, stable: ok, note: (!ok).then(|| tr!("NeoForge en bêta uniquement")) }).collect())
        }
    })
}

/// Builds (Paper, Purpur) ou versions du chargeur de mods, la plus récente d'abord.
pub async fn list_loaders(kind: ServerType, mc: &str) -> Result<Vec<VersionOption>> {
    check(mc)?;
    Ok(match kind {
        ServerType::Vanilla => vec![],
        ServerType::Paper => {
            let b: Vec<Value> = cached_json(&format!("{PAPER}/versions/{mc}/builds")).await?;
            b.iter()
                .filter_map(|b| {
                    let ch = b["channel"].as_str().unwrap_or("?");
                    Some(VersionOption { id: b["id"].as_u64()?.to_string(), stable: ch == "STABLE", note: (ch != "STABLE").then(|| tr!("canal {0}", ch)) })
                })
                .collect()
        }
        ServerType::Purpur => {
            let v: Value = cached_json(&format!("{PURPUR}/{mc}")).await?;
            v["builds"]["all"].as_array().into_iter().flatten().filter_map(Value::as_str).rev().map(stable).collect()
        }
        ServerType::Fabric => {
            let l: Vec<Value> = cached_json(&format!("{FABRIC}/versions/loader/{mc}")).await?;
            l.iter().filter_map(|x| Some(VersionOption { id: x["loader"]["version"].as_str()?.into(), stable: x["loader"]["stable"] == true, note: None })).collect()
        }
        ServerType::Forge => {
            let p: Value = cached_json(FORGE_PROMOS).await?;
            let rec = p["promos"][format!("{mc}-recommended")].as_str().unwrap_or("").to_owned();
            let prefix = format!("{mc}-");
            newest_first(maven(FORGE).await?.iter().filter_map(|v| v.strip_prefix(&prefix)).map(|v| VersionOption { id: v.into(), stable: v == rec, note: (v == rec).then(|| tr!("recommandée")) }).collect())
        }
        ServerType::Neoforge => {
            let l = maven(NEOFORGE).await?.into_iter().filter(|v| neoforge_mc(v).as_deref() == Some(mc));
            newest_first(l.map(|v| VersionOption { stable: !v.contains('-'), note: v.contains('-').then(|| tr!("bêta")), id: v }).collect())
        }
    })
}

async fn maven(base: &str) -> Result<Vec<String>> {
    let xml = cached(&format!("{base}/maven-metadata.xml")).await?;
    Ok(xml.split("<version>").skip(1).filter_map(|s| s.split_once("</version>")).map(|(v, _)| v.trim().to_owned()).filter(|v| check(v).is_ok()).collect())
}

/// 21.1.192 → 1.21.1 ; 21.0.x → 1.21 ; schéma de 2026 : 26.4.0.34-beta → 26.4.
fn neoforge_mc(v: &str) -> Option<String> {
    let p: Vec<u32> = v.split('-').next()?.split('.').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    match p[..] {
        [a @ 20..=25, 0, _] => Some(format!("1.{a}")),
        [a @ 20..=25, b, _] => Some(format!("1.{a}.{b}")),
        [a, b, 0, _] if a >= 26 => Some(format!("{a}.{b}")),
        [a, b, c, _] if a >= 26 => Some(format!("{a}.{b}.{c}")),
        _ => None,
    }
}

async fn pick_loader(kind: ServerType, mc: &str, wanted: Option<&str>) -> Result<Option<String>> {
    let l = list_loaders(kind, mc).await?;
    Ok(match wanted {
        Some(w) => l.iter().find(|x| x.id == w),
        None => l.iter().find(|x| x.stable).or(l.first()),
    }
    .map(|x| x.id.clone()))
}

pub async fn resolve(kind: ServerType, mc: &str, loader: Option<&str>) -> Result<Install> {
    check(mc)?;
    loader.map_or(Ok(()), check)?;
    let java = java_for(mc).await?;
    let mut out = Install { kind, mc: mc.into(), loader: None, java, installer: false, artifacts: vec![], warnings: vec![], fabric: None };
    match kind {
        ServerType::Vanilla => {
            out.artifacts.push(mojang_server(mc).await?);
            out.warnings.push(tr!("Mojang publie une empreinte SHA-1 : vérification plus faible que SHA-256, téléchargement limité à la source officielle HTTPS."));
        }
        ServerType::Paper => {
            let info: Value = cached_json(&format!("{PAPER}/versions/{mc}")).await?;
            let id = pick_loader(kind, mc, loader).await?;
            let builds: Vec<Value> = cached_json(&format!("{PAPER}/versions/{mc}/builds")).await?;
            let Some(b) = builds.iter().find(|b| b["id"].as_u64().map(|n| n.to_string()) == id && id.is_some()) else {
                bail!("Aucun build Paper disponible pour {0}.", mc; "Choisis une autre version.")
            };
            let d = &b["downloads"]["server:default"];
            let (Some(url), Some(hash)) = (d["url"].as_str(), d["checksums"]["sha256"].as_str().and_then(|h| Hash::new(Algo::Sha256, h))) else {
                bail!("Le build Paper n'a pas d'empreinte officielle."; "Choisis un autre build.")
            };
            let ch = b["channel"].as_str().unwrap_or("?");
            if ch != "STABLE" {
                out.warnings.push(tr!("Ce build Paper est sur le canal « {0} » (pas stable).", ch));
            }
            out.java = java.max(info["version"]["java"]["version"]["minimum"].as_u64().unwrap_or(0) as u32);
            out.artifacts.push(Artifact { url: url.into(), file: "server.jar".into(), hash, size: d["size"].as_u64() });
            out.loader = id;
        }
        ServerType::Purpur => {
            let v: Value = cached_json(&format!("{PURPUR}/{mc}")).await?;
            let id = loader.or(v["builds"]["latest"].as_str()).unwrap_or("").to_owned();
            check(&id)?;
            let b: Value = json(&format!("{PURPUR}/{mc}/{id}")).await?;
            if b["result"] != "SUCCESS" {
                bail!("Ce build Purpur a échoué à la compilation."; "Choisis un autre build.");
            }
            let hash = [("sha512", Algo::Sha512), ("sha256", Algo::Sha256), ("md5", Algo::Md5)].into_iter().find_map(|(k, a)| Hash::new(a, b[k].as_str()?));
            let Some(hash) = hash else { bail!("Empreinte officielle Purpur manquante ou invalide."; "Réessaie plus tard.") };
            if hash.algo == Algo::Md5 {
                out.warnings.push(tr!("Purpur ne publie qu'une empreinte MD5 : la vérification protège contre un fichier abîmé, mais c'est une vérification faible."));
            }
            if b["metadata"]["type"] == "experimental" {
                out.warnings.push(tr!("Ce build Purpur est marqué « expérimental » par ses auteurs."));
            }
            out.artifacts.push(Artifact { url: format!("{PURPUR}/{mc}/{id}/download"), file: "server.jar".into(), hash, size: None });
            out.loader = Some(id);
        }
        ServerType::Fabric => {
            let Some(id) = pick_loader(kind, mc, loader).await? else { bail!("Fabric n'est pas disponible pour {0}.", mc; "Choisis une autre version.") };
            let p: Value = json(&format!("{FABRIC}/versions/loader/{mc}/{id}/server/json")).await?;
            let libs = p["libraries"].as_array().cloned().unwrap_or_default();
            if p["mainClass"] != FABRIC_MAIN || libs.is_empty() || libs.len() > 200 {
                bail!("Profil Fabric inattendu : installation refusée par sécurité."; "Réessaie plus tard ou choisis une autre version.");
            }
            let arts = futures_util::future::try_join_all(libs.iter().map(fabric_lib)).await?;
            // Seuls des réglages « -XX: » simples sont repris du profil : jamais un agent ni un chemin.
            let safe = |a: &str| a.strip_prefix("-XX:").is_some_and(|x| x.len() <= 60 && x.trim_start_matches(['+', '-']).bytes().all(|b| b.is_ascii_alphanumeric()));
            let jvm = p["arguments"]["jvm"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|a| safe(a)).map(str::to_owned).collect();
            out.fabric = Some(FabricLaunch { jvm, classpath: arts.iter().map(|a| a.file.clone()).collect() });
            out.artifacts.push(mojang_server(mc).await?);
            out.artifacts.extend(arts);
            out.loader = Some(id);
        }
        ServerType::Forge | ServerType::Neoforge => {
            let name = kind.label();
            let Some(id) = pick_loader(kind, mc, loader).await? else { bail!("{0} n'est pas disponible pour {1}.", name, mc; "Choisis une autre version.") };
            let url = if kind == ServerType::Forge { format!("{FORGE}/{mc}-{id}/forge-{mc}-{id}-installer.jar") } else { format!("{NEOFORGE}/{id}/neoforge-{id}-installer.jar") };
            let sha = text(&format!("{url}.sha256"), 1024).await?;
            let Some(hash) = sha.split_whitespace().next().and_then(|h| Hash::new(Algo::Sha256, h)) else {
                bail!("Empreinte {0} illisible.", name; "Réessaie plus tard ou choisis une autre version.")
            };
            out.installer = true;
            out.artifacts.push(Artifact { url, file: format!("{}-installer.jar", kind.id()), hash, size: None });
            out.warnings.push(tr!("L'installeur officiel de {0} va s'exécuter et télécharger ses bibliothèques depuis les dépôts de {0} et de Mojang.", name));
            if id.contains('-') && kind == ServerType::Neoforge {
                out.warnings.push(tr!("Cette version de NeoForge est une bêta."));
            }
            out.loader = Some(id);
        }
    }
    Ok(out)
}

/// Bibliothèque Fabric : chemin Maven et empreinte (profil, sinon fichier publié à côté). Aucune = refus.
async fn fabric_lib(lib: &Value) -> Result<Artifact> {
    let name = lib["name"].as_str().unwrap_or("");
    let p: Vec<&str> = name.split(':').collect();
    if !(3..=4).contains(&p.len()) || p.iter().any(|x| check(x).is_err()) {
        bail!("Profil Fabric inattendu : installation refusée par sécurité."; "Réessaie plus tard ou choisis une autre version.");
    }
    let tail = p.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    let rel = format!("{}/{}/{}/{}-{}{tail}.jar", p[0].replace('.', "/"), p[1], p[2], p[1], p[2]);
    let url = format!("{}/{rel}", lib["url"].as_str().unwrap_or("https://maven.fabricmc.net").trim_end_matches('/'));
    let mut hash = lib["sha512"].as_str().and_then(|h| Hash::new(Algo::Sha512, h)).or_else(|| Hash::new(Algo::Sha256, lib["sha256"].as_str()?));
    for (ext, a) in [("sha512", Algo::Sha512), ("sha256", Algo::Sha256)] {
        if hash.is_none()
            && let Ok(s) = text(&format!("{url}.{ext}"), 1024).await
        {
            hash = s.split_whitespace().next().and_then(|h| Hash::new(a, h));
        }
    }
    let Some(hash) = hash else { bail!("Aucune empreinte officielle pour {0} : installation refusée.", name; "Réessaie plus tard ou choisis une autre version de Fabric.") };
    Ok(Artifact { url, file: format!("libraries/{rel}"), hash, size: lib["size"].as_u64() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordre_des_versions() {
        for (a, b) in [("1.21.4", "1.9"), ("26.1", "1.21.11"), ("1.21.1", "1.21"), ("1.20.1-47.4.0", "1.20.1-47.3.9")] {
            assert!(compare(a, b) == Ordering::Greater && compare(b, a) == Ordering::Less, "{a} {b}");
        }
        assert!(at_least("1.17", "1.17") && !at_least("1.16.5", "1.17") && at_least("26.4", "1.17"));
    }

    #[test]
    fn neoforge_vers_minecraft() {
        for (v, mc) in [("21.1.192", Some("1.21.1")), ("21.0.5", Some("1.21")), ("26.4.0.34-beta", Some("26.4")), ("26.1.2.122", Some("26.1.2")), ("1.2", None), ("x.1.2", None)] {
            assert_eq!(neoforge_mc(v).as_deref(), mc, "{v}");
        }
    }

    #[test]
    fn versions_piegees() {
        for bad in ["", "../x", "1/2", "1..2", "-x", "a b", "1.2\n", &"1".repeat(65), "é"] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
    }
}
