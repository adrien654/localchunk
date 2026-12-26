//! Données enregistrées. Même format que les versions 1.x : un serveur existant s'ouvre tel quel, et tout champ
//! inconnu est conservé.
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub type Hashes = BTreeMap<String, String>;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ServerType {
    Vanilla,
    Paper,
    Purpur,
    Fabric,
    Forge,
    Neoforge,
}

impl ServerType {
    pub const ALL: [Self; 6] = [Self::Vanilla, Self::Paper, Self::Purpur, Self::Fabric, Self::Forge, Self::Neoforge];

    pub fn label(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Paper => "Paper",
            Self::Purpur => "Purpur",
            Self::Fabric => "Fabric",
            Self::Forge => "Forge",
            Self::Neoforge => "NeoForge",
        }
    }

    pub fn id(self) -> &'static str {
        ["vanilla", "paper", "purpur", "fabric", "forge", "neoforge"][self as usize]
    }

    pub fn plugins(self) -> bool {
        matches!(self, Self::Paper | Self::Purpur)
    }

    pub fn mods(self) -> bool {
        matches!(self, Self::Fabric | Self::Forge | Self::Neoforge)
    }
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum NetworkMode {
    #[default]
    Localhost,
    Lan,
    Playit,
    P2p,
}

/// Mode inconnu ou absent : le plus fermé, « ce PC uniquement ».
impl<'de> Deserialize<'de> for NetworkMode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(d)?.as_str() {
            Some("lan") => Self::Lan,
            Some("playit") => Self::Playit,
            Some("p2p") => Self::P2p,
            _ => Self::Localhost,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum LaunchSpec {
    Jar { jar: String },
    Argsfile {
        #[serde(rename = "argsFile")]
        args_file: String,
    },
}

impl LaunchSpec {
    pub fn file(&self) -> &str {
        match self {
            Self::Jar { jar } => jar,
            Self::Argsfile { args_file } => args_file,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Firewall {
    pub port: u16,
    pub java_exe: String,
    #[serde(default)]
    pub scope_version: u32,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Discord {
    pub url: String,
    pub players: bool,
    pub status: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum AlertKind {
    NewOp,
    ContentChanged,
    Tampered,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct SecurityAlert {
    pub id: String,
    pub kind: AlertKind,
    pub at: String,
    pub message: String,
    pub detail: Vec<String>,
    /// Empreintes au moment de l'alerte : « accepter » ne vaut que pour ces fichiers, dans cet état.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Hashes>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    Restart,
    Backup,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTask {
    pub id: String,
    pub kind: TaskKind,
    /// 0 = dimanche … 6 = samedi.
    pub days: Vec<u8>,
    /// Heure locale « HH:MM ».
    pub time: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_result: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum HybridKind {
    Arclight,
    Youer,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HybridInfo {
    pub kind: HybridKind,
    pub version: String,
    pub sha256: String,
    pub jar: String,
    pub previous_launch: Option<LaunchSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_deps: Option<Hashes>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ServerType,
    pub mc_version: String,
    pub loader_version: Option<String>,
    pub java_major: u32,
    pub ram_mb: u64,
    pub port: u16,
    /// Absent des backups : le dossier appartient au PC, pas au serveur.
    #[serde(default, skip_serializing_if = "no_path")]
    pub dir: PathBuf,
    #[serde(default)]
    pub network: NetworkMode,
    #[serde(default)]
    pub firewall: Option<Firewall>,
    #[serde(default)]
    pub eula_accepted_at: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub launch: Option<LaunchSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ready_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule: Vec<ScheduleTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hybrid: Option<HybridInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub libs_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_deps: Option<Hashes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_snapshot: Option<Hashes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_refs: Option<Hashes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_ops: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_whitelist: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_backup_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub security_alerts: Vec<SecurityAlert>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord: Option<Discord>,
    /// Champs d'une autre version, conservés tels quels.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn no_path(p: &PathBuf) -> bool {
    p.as_os_str().is_empty()
}

impl ServerConfig {
    /// Dossier et type de contenu ajoutable : « plugins » ou « mods ».
    pub fn content_dir(&self) -> Option<&'static str> {
        if self.kind.plugins() { Some("plugins") } else if self.kind.mods() { Some("mods") } else { None }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    #[default]
    Stopped,
    Installing,
    Starting,
    Running,
    Stopping,
    BackingUp,
    Restoring,
    Crashed,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default, skip_serializing_if = "no_path")]
    pub backups_root: PathBuf,
    #[serde(default)]
    pub playit_enabled: bool,
    #[serde(default = "ten")]
    pub retention: usize,
    #[serde(default = "yes")]
    pub notifications: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn ten() -> usize {
    10
}
fn yes() -> bool {
    true
}

/// Date au format des versions 1.x : « 2026-12-25T21:04:05.123Z ».
pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
