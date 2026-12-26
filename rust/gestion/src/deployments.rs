//! Historique des changements faits par l'application : chacun peut être annulé.
use crate::backups::Scope;
use crate::fs_safe::{random_hex, read_json, write_json};
use crate::model::now_iso;
use crate::text::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Creation,
    Version,
    ModAdd,
    ModUpdate,
    ModRemove,
    ModToggle,
    Pack,
    Config,
    Anticheat,
    Hybrid,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Ok,
    Failed,
    RolledBack,
}

/// Résultat du premier démarrage après le changement.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Check {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "ok")]
    Ok,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "n/a")]
    None,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub at: String,
    pub kind: Kind,
    pub summary: String,
    pub changes: Vec<String>,
    /// Backup fait juste avant (aucun pour une création).
    pub before: Option<String>,
    pub after: Option<String>,
    pub scope: Scope,
    pub status: Outcome,
    pub start_check: Check,
    pub size_bytes: u64,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Record {
    pub fn new(kind: Kind, summary: &str, scope: Scope) -> Self {
        Self {
            id: String::new(), at: String::new(), kind, summary: summary.into(), changes: vec![], before: None, after: None, scope, status: Outcome::Ok,
            start_check: if scope == Scope::Full { Check::Pending } else { Check::None }, size_bytes: 0, note: String::new(), error: None, extra: Map::new(),
        }
    }
}

pub struct Log {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Log {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, lock: Mutex::new(()) }
    }

    fn file(&self, server: &str) -> PathBuf {
        debug_assert!(server.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
        self.dir.join(format!("{server}.json"))
    }

    pub fn list(&self, server: &str) -> Vec<Record> {
        read_json(&self.file(server)).ok().flatten().unwrap_or_default()
    }

    pub fn add(&self, server: &str, mut r: Record) -> Result<Record> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        r.id = random_hex(6);
        r.at = now_iso();
        // Historique illisible : une erreur, jamais un écrasement.
        let mut l: Vec<Record> = read_json(&self.file(server))?.unwrap_or_default();
        l.insert(0, r.clone());
        l.truncate(500);
        write_json(&self.file(server), &l)?;
        Ok(r)
    }

    pub fn update(&self, server: &str, mut f: impl FnMut(&mut Record)) -> Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut l: Vec<Record> = read_json(&self.file(server))?.unwrap_or_default();
        let before = l.clone();
        l.iter_mut().for_each(&mut f);
        if l == before { Ok(()) } else { write_json(&self.file(server), &l) }
    }
}
