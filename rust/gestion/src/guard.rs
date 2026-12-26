//! Protection du PC contre un joueur connecté, et contrôle des fichiers avant chaque démarrage.
use crate::fs_safe::{self, join_rel, sha256_file, sha256_many};
use crate::model::{Hashes, LaunchSpec, ServerType};
use crate::text::Result;
use crate::versions::at_least;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

// ---------------------------------------------------------------------------
// Java : failles du type Log4Shell (CVE-2021-44228), où un simple message dans le chat fait charger du code distant
// ---------------------------------------------------------------------------
const JVM: &[&str] = &[
    "-Dlog4j2.formatMsgNoLookups=true",
    "-Djdk.jndi.object.factoriesFilter=!*",
    "-Dcom.sun.jndi.ldap.object.trustURLCodebase=false",
    "-Dcom.sun.jndi.rmi.object.trustURLCodebase=false",
    "-Dcom.sun.jndi.cosnaming.object.trustURLCodebase=false",
    "-Dcom.sun.jndi.ldap.object.trustSerialData=false",
];

/// Avant 1.17, `formatMsgNoLookups` ne suffit pas : il faut une configuration log4j sans « lookups ». Vanilla et
/// Fabric gardent le log4j d'origine ; les autres serveurs ont la leur.
fn log4j(kind: ServerType, mc: &str) -> Option<(&'static str, &'static str, &'static str)> {
    if !matches!(kind, ServerType::Vanilla | ServerType::Fabric) || at_least(mc, "1.17") || !at_least(mc, "1.7") {
        return None;
    }
    Some(if at_least(mc, "1.12") { ("nolookups", "%msg{nolookups}", "") } else { ("filter", "%msg", r#"<RegexFilter regex="(?s).*\$\{[^}]*\}.*" onMatch="DENY" onMismatch="NEUTRAL"/>"#) })
}

/// Arguments de sécurité. Le fichier log4j est réécrit à chaque démarrage, hors du dossier du serveur.
pub fn jvm_args(kind: ServerType, mc: &str, dir: &Path) -> Result<Vec<String>> {
    let mut out: Vec<String> = JVM.iter().map(|s| (*s).to_owned()).collect();
    if let Some((name, msg, filter)) = log4j(kind, mc) {
        let layout = format!(r#"<PatternLayout pattern="[%d{{HH:mm:ss}}] [%t/%level]: {msg}%n"/>"#);
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Configuration status="WARN">
  <Appenders>
    <Console name="SysOut" target="SYSTEM_OUT">{layout}</Console>
    <RollingRandomAccessFile name="File" fileName="logs/latest.log" filePattern="logs/%d{{yyyy-MM-dd}}-%i.log.gz">
      {layout}
      <Policies><TimeBasedTriggeringPolicy/><OnStartupTriggeringPolicy/></Policies>
    </RollingRandomAccessFile>
  </Appenders>
  <Loggers>
    <Root level="info">
      <filters>{filter}<MarkerFilter marker="NETWORK_PACKETS" onMatch="DENY" onMismatch="NEUTRAL"/></filters>
      <AppenderRef ref="SysOut"/>
      <AppenderRef ref="File"/>
    </Root>
  </Loggers>
</Configuration>
"#
        );
        let f = dir.join(format!("log4j2-{name}.xml"));
        fs_safe::write_atomic(&f, xml.as_bytes())?;
        out.push(format!("-Dlog4j.configurationFile={}", url::Url::from_file_path(&f).map_err(|()| crate::text::Error::technical("chemin"))?));
    }
    Ok(out)
}

/// « @fichier » n'existe qu'à partir de Java 9.
pub fn args_file(file: &str, java: u32, dir: &Path) -> Result<Vec<String>> {
    if java >= 9 {
        return Ok(vec![format!("@{file}")]);
    }
    let s = std::fs::read_to_string(join_rel(dir, file))?;
    Ok(s.lines().map(|l| l.strip_prefix('"').and_then(|l| l.strip_suffix('"')).unwrap_or(l)).filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

// ---------------------------------------------------------------------------
// Empreintes
// ---------------------------------------------------------------------------
pub fn hash_launch(dir: &Path, l: &LaunchSpec) -> Option<String> {
    sha256_file(&join_rel(dir, l.file())).ok()
}

/// Bibliothèques citées par le fichier d'arguments (Fabric, Forge, NeoForge) et jar du jeu de Fabric.
pub fn launch_deps(dir: &Path, l: Option<&LaunchSpec>) -> Result<Hashes> {
    let Some(LaunchSpec::Argsfile { args_file }) = l else { return Ok(Hashes::new()) };
    let text = std::fs::read_to_string(join_rel(dir, args_file)).unwrap_or_default();
    let split = |c: char| c.is_whitespace() || ";:\"".contains(c);
    let names: BTreeSet<String> = text
        .split(split)
        .filter_map(|t| t.strip_prefix("-Dfabric.gameJarPath=").or_else(|| t.get(..10).filter(|p| p.eq_ignore_ascii_case("libraries/") || p.eq_ignore_ascii_case("libraries\\")).map(|_| t)))
        .filter(|f| f.to_ascii_lowercase().ends_with(".jar") && !f.contains("..") && !f.contains(['*', '?', '<', '>', '|']))
        .map(|f| f.replace('\\', "/"))
        .collect();
    let (here, absent): (Vec<_>, Vec<_>) = names.into_iter().partition(|f| join_rel(dir, f).is_file());
    let paths: Vec<PathBuf> = here.iter().map(|f| join_rel(dir, f)).collect();
    let mut out: Hashes = here.into_iter().zip(sha256_many(&paths)?).collect();
    out.extend(absent.into_iter().map(|f| (f, "absent".to_owned())));
    Ok(out)
}

pub fn is_library(f: &str) -> bool {
    f.get(..10).is_some_and(|p| p.eq_ignore_ascii_case("libraries/"))
}

/// Empreinte globale des bibliothèques, telle que l'enregistraient les versions 1.2.6 et antérieures.
pub fn legacy_libs(deps: &Hashes) -> Option<String> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    let libs: Vec<_> = deps.iter().filter(|(f, _)| is_library(f)).collect();
    libs.iter().for_each(|(f, v)| h.update(format!("{f}={v}\n")));
    (!libs.is_empty()).then(|| lc_coeur::code::hex(&h.finalize()))
}

/// Dossier de mises à jour de Bukkit : ses .jar remplacent les plugins au démarrage. None = désactivé.
fn update_folder(dir: &Path) -> Option<String> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s+update-folder:[ \t]*(?:"([^"\r\n]*)"|'([^'\r\n]*)'|([^#\r\n]*))"#).unwrap());
    let text = std::fs::read_to_string(dir.join("bukkit.yml")).unwrap_or_default();
    let v = KEY.captures(&text).map_or("update".into(), |c| c.iter().skip(1).flatten().map(|m| m.as_str().trim().to_owned()).next().unwrap_or_default());
    (!v.is_empty() && v != "~" && v != "null").then(|| v.replace('\\', "/"))
}

/// Empreintes des mods et plugins actifs, et de ceux en attente dans plugins/update. Un fichier ajouté ou modifié sans
/// passer par l'application est ainsi repéré. Les liens sont suivis : Java les charge aussi.
pub fn content_snapshot(dir: &Path) -> Result<Hashes> {
    let mut subs = vec!["mods".to_owned(), "plugins".to_owned()];
    subs.extend(update_folder(dir).map(|u| format!("plugins/{u}")));
    let mut names = vec![];
    for sub in subs {
        for e in std::fs::read_dir(join_rel(dir, &sub)).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.to_ascii_lowercase().ends_with(".jar") && e.path().is_file() {
                names.push((format!("{sub}/{n}"), e.path()));
            }
        }
    }
    let paths: Vec<PathBuf> = names.iter().map(|(_, p)| p.clone()).collect();
    Ok(names.into_iter().map(|(n, _)| n).zip(sha256_many(&paths)?).collect())
}

/// Nouvelle référence après un changement fait par l'application : SEULS les fichiers touchés par ce changement sont
/// acceptés. Un fichier déjà altéré avant garde son ancienne référence, donc il reste signalé.
pub fn adopt(reference: &Hashes, before: &Hashes, after: &Hashes) -> Hashes {
    after.iter().filter_map(|(k, v)| if before.get(k) == Some(v) { reference.get(k).map(|r| (k.clone(), r.clone())) } else { Some((k.clone(), v.clone())) }).collect()
}

pub struct Diff {
    pub added: Hashes,
    pub changed: Hashes,
}

pub fn diff(reference: &Hashes, now: &Hashes) -> Diff {
    let (mut added, mut changed) = (Hashes::new(), Hashes::new());
    for (k, v) in now {
        match reference.get(k) {
            None => { added.insert(k.clone(), v.clone()); }
            Some(r) if r != v => { changed.insert(k.clone(), v.clone()); }
            _ => {}
        }
    }
    Diff { added, changed }
}

/// Paper charge une copie convertie des plugins sans la revérifier : elle est refaite à chaque démarrage depuis les
/// fichiers contrôlés. « remap-classpath » (long à refaire) n'est jamais chargé.
pub fn drop_remapped(dir: &Path) -> Result<()> {
    for e in std::fs::read_dir(dir.join("plugins/.paper-remapped")).into_iter().flatten().flatten() {
        if e.file_name() != "remap-classpath" {
            if e.path().is_dir() { fs_safe::remove_dir(&e.path())? } else { std::fs::remove_file(e.path())? }
        }
    }
    Ok(())
}

/// Opérateurs de ops.json, en minuscules.
pub fn read_ops(dir: &Path) -> Vec<String> {
    let v: Value = std::fs::read(dir.join("ops.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let ok = |n: &String| (1..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    v.as_array().into_iter().flatten().filter_map(|e| Some(e["name"].as_str()?.to_lowercase())).filter(ok).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        std::env::temp_dir().join(format!("lc-guard-{}", fs_safe::random_hex(4)))
    }
    fn put(d: &Path, f: &str, c: &str) {
        fs_safe::write_atomic(&join_rel(d, f), c.as_bytes()).unwrap();
    }

    #[test]
    fn log4shell() {
        let d = tmp();
        for (k, v, want) in [(ServerType::Vanilla, "1.16.5", "nolookups"), (ServerType::Fabric, "1.14", "nolookups"), (ServerType::Vanilla, "1.8.9", "filter")] {
            let a = jvm_args(k, v, &d).unwrap();
            assert!(a.last().unwrap().ends_with(&format!("log4j2-{want}.xml")) && a.len() == JVM.len() + 1);
        }
        assert!(std::fs::read_to_string(d.join("log4j2-filter.xml")).unwrap().contains(r"(?s).*\$\{[^}]*\}.*"));
        assert_eq!(jvm_args(ServerType::Vanilla, "1.21.4", &d).unwrap().len(), JVM.len());
        assert_eq!(jvm_args(ServerType::Paper, "1.8.8", &d).unwrap().len(), JVM.len());
        fs_safe::remove_dir(&d).unwrap();
    }

    #[test]
    fn fichiers_surveilles() {
        let d = tmp();
        put(&d, "args.txt", "-XX:+A\n-Dfabric.gameJarPath=server.jar\n-cp\nlibraries/a/b.jar;libraries\\c.jar:libraries/../x.jar\n");
        put(&d, "server.jar", "s");
        put(&d, "libraries/a/b.jar", "b");
        let deps = launch_deps(&d, Some(&LaunchSpec::Argsfile { args_file: "args.txt".into() })).unwrap();
        assert_eq!(deps.keys().collect::<Vec<_>>(), ["libraries/a/b.jar", "libraries/c.jar", "server.jar"]);
        assert_eq!(deps["libraries/c.jar"], "absent");
        put(&d, "plugins/A.jar", "1");
        put(&d, "plugins/maj/B.JAR", "2");
        put(&d, "plugins/config.yml", "x");
        put(&d, "bukkit.yml", "settings:\n  allow-end: true\n  update-folder: maj # dossier\n");
        let s = content_snapshot(&d).unwrap();
        assert_eq!(s.keys().collect::<Vec<_>>(), ["plugins/A.jar", "plugins/maj/B.JAR"]);
        put(&d, "bukkit.yml", "settings:\n  update-folder: ''\n");
        assert_eq!(content_snapshot(&d).unwrap().len(), 1);
        put(&d, "plugins/.paper-remapped/A.jar", "piégé");
        put(&d, "plugins/.paper-remapped/remap-classpath/x", "x");
        drop_remapped(&d).unwrap();
        assert!(!d.join("plugins/.paper-remapped/A.jar").exists() && d.join("plugins/.paper-remapped/remap-classpath/x").exists());
        fs_safe::remove_dir(&d).unwrap();
    }

    #[test]
    fn adoption_ne_blanchit_rien() {
        let h = |l: &[(&str, &str)]| l.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect::<Hashes>();
        // « sale » était déjà modifié avant l'opération ; « neuf » est ajouté par elle ; « maj » mis à jour par elle.
        let r = adopt(&h(&[("sale", "1"), ("maj", "1"), ("vieux", "1")]), &h(&[("sale", "2"), ("maj", "1"), ("intrus", "9")]), &h(&[("sale", "2"), ("maj", "3"), ("neuf", "1"), ("intrus", "9")]));
        assert_eq!(r, h(&[("sale", "1"), ("maj", "3"), ("neuf", "1")]));
        let d = diff(&r, &h(&[("sale", "2"), ("maj", "3"), ("neuf", "1"), ("intrus", "9")]));
        assert_eq!((d.added, d.changed), (h(&[("intrus", "9")]), h(&[("sale", "2")])));
    }
}
