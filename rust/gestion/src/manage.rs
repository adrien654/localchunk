//! Suite du gestionnaire : réglages, joueurs, fichiers, backups, changements annulables, mods, imports, planning.
use crate::anticheat::{self as ac, GrimAlert, GrimMode, Protections};
use crate::backups::{self, Meta, Part, Request, Scope};
use crate::content::{self, Choice, Installed, Kind, Target};
use crate::deployments::{self, Check, Outcome, Record};
use crate::fs_safe::{self, confined, copy_dir, folder_name, is_inside, join_rel, random_hex, remove_dir, walk, write_atomic};
use crate::hybrid::{self, Build};
use crate::manager::*;
use crate::model::*;
use crate::process::{Event, Proc, State};
use crate::props::{self, Properties};
use crate::text::{Error, Result};
use crate::{archive, bail, discord, download, err, guard, system, tr, versions};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn player(n: &str) -> Result<String> {
    if (3..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Ok(n.into());
    }
    bail!("Pseudo invalide."; "Un pseudo Minecraft fait 3 à 16 caractères : lettres, chiffres et « _ » uniquement.")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Allow,
    Disallow,
    Op,
    Deop,
    Kick,
    Ban,
    Pardon,
}

#[derive(Clone, Debug, Default)]
pub struct Players {
    pub online: Vec<String>,
    pub allowed: Vec<String>,
    /// Seront ajoutés au prochain démarrage.
    pub pending: Vec<String>,
    pub ops: Vec<String>,
    /// Pseudo et raison.
    pub banned: Vec<(String, String)>,
}

// ---------------------------------------------------------------------------
// Réglages de server.properties proposés dans le formulaire (jamais ceux de sécurité, qui sont imposés)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FieldKind {
    Text(usize),
    Int(u32, u32),
    Bool,
    Enum(&'static [(&'static str, &'static str)]),
}

pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
    pub help: &'static str,
}

const fn field(key: &'static str, label: &'static str, kind: FieldKind, help: &'static str) -> Field {
    Field { key, label, kind, help }
}

pub const FIELDS: &[Field] = &[
    field("motd", "Message d'accueil (MOTD)", FieldKind::Text(59), "Texte affiché dans la liste des serveurs (59 caractères max). Les codes couleur § sont acceptés."),
    field("max-players", "Joueurs maximum", FieldKind::Int(1, 200), ""),
    field("gamemode", "Mode de jeu", FieldKind::Enum(&[("survival", "Survie"), ("creative", "Créatif"), ("adventure", "Aventure"), ("spectator", "Spectateur")]), ""),
    field("difficulty", "Difficulté", FieldKind::Enum(&[("peaceful", "Paisible"), ("easy", "Facile"), ("normal", "Normale"), ("hard", "Difficile")]), ""),
    field("hardcore", "Hardcore", FieldKind::Bool, ""),
    field("pvp", "Combat entre joueurs (PvP)", FieldKind::Bool, ""),
    field("allow-flight", "Autoriser le vol", FieldKind::Bool, "Désactivé : les joueurs qui volent sans mod de vol sont expulsés."),
    field("spawn-monsters", "Monstres", FieldKind::Bool, ""),
    field("view-distance", "Distance d'affichage (chunks)", FieldKind::Int(3, 32), "Plus haut = plus beau mais plus de RAM et de CPU. 10 est un bon compromis."),
    field("simulation-distance", "Distance de simulation (chunks)", FieldKind::Int(3, 32), ""),
    field("spawn-protection", "Protection du spawn (blocs)", FieldKind::Int(0, 1000), ""),
    field("level-seed", "Graine du monde", FieldKind::Text(100), "Utilisée uniquement quand un nouveau monde est généré."),
    field("player-idle-timeout", "Expulsion des joueurs inactifs (minutes, 0 = jamais)", FieldKind::Int(0, 1440), ""),
];

fn check_field(f: &Field, v: &str) -> Result<()> {
    let label = tr_key(f.label);
    let ok = match f.kind {
        FieldKind::Bool => v == "true" || v == "false",
        FieldKind::Enum(o) => o.iter().any(|(k, _)| *k == v),
        FieldKind::Text(max) => v.chars().count() <= max && !v.contains(['\r', '\n', '\0']),
        FieldKind::Int(min, max) => {
            if !v.parse::<u32>().is_ok_and(|n| (min..=max).contains(&n)) {
                bail!("« {0} » doit être un nombre entre {1} et {2}.", label, min, max; "Corrige la valeur.");
            }
            true
        }
    };
    if ok { Ok(()) } else { bail!("Valeur invalide pour « {0} ».", label; "Corrige la valeur.") }
}

fn tr_key(k: &str) -> String {
    crate::text::t(k)
}

// ---------------------------------------------------------------------------
// Fichiers
// ---------------------------------------------------------------------------
const EDITABLE: &[&str] = &["properties", "json", "json5", "yml", "yaml", "toml", "txt", "cfg", "conf", "ini", "mcmeta", "snbt"];
const READABLE: &[&str] = &["log", "md"];
const MAX_EDIT: u64 = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub editable: bool,
    pub viewable: bool,
}

fn extension(n: &str) -> String {
    n.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase())
}

/// Dossiers acceptés depuis un server pack.
const PACK_DIRS: &[&str] = &["mods", "config", "defaultconfigs", "kubejs", "plugins", "resourcepacks", "global_packs", "openloader", "scripts", "packmenu"];
const PROGRAMS: &[&str] = &["bat", "cmd", "sh", "bash", "ps1", "psm1", "vbs", "vbe", "wsf", "hta", "exe", "msi", "dll", "com", "scr", "pif", "cpl", "lnk", "reg", "so", "dylib", "run", "appimage", "desktop", "deb", "rpm", "py", "pl"];

/// Reconnu à son contenu, quel que soit son nom : Windows, Linux, macOS, script « #! ».
fn is_program(p: &Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 4];
    let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut b)).unwrap_or(0);
    let h = &b[..n];
    h.starts_with(b"MZ") || h.starts_with(b"#!") || [b"\x7fELF", b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe"].iter().any(|m| h == *m)
}

fn blocked_name(rel: &str) -> bool {
    let n = rel.rsplit('/').next().unwrap_or("").to_lowercase();
    n.split('.').skip(1).any(|e| PROGRAMS.contains(&e) && (n.ends_with(e) || e == "so"))
}

fn world_root(dir: &Path, depth: u8) -> Option<PathBuf> {
    if dir.join("level.dat").is_file() { return Some(dir.into()); }
    if depth == 0 { return None; }
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with("__MACOSX")).find_map(|e| world_root(&e.path(), depth - 1))
}

#[derive(Debug)]
pub struct Plan {
    pub main: Choice,
    pub deps: Vec<Choice>,
    pub missing: Vec<String>,
    pub conflicts: Vec<String>,
    pub risks: Vec<String>,
}

pub struct AntiCheat {
    pub worlds: bool,
    pub overworld: Option<u8>,
    pub nether: Option<u8>,
    /// Anti-xray intégré : Paper et Purpur seulement, jamais sur un hybride.
    pub xray: bool,
    /// Le serveur a redémarré depuis le dernier changement.
    pub xray_live: bool,
    pub grim: Option<String>,
    pub grim_mode: Option<GrimMode>,
    pub grim_live: bool,
    pub core_protect: Option<String>,
    pub core_live: bool,
    pub alerts: Vec<GrimAlert>,
    pub risky: Vec<String>,
}

impl Manager {
    // -----------------------------------------------------------------------
    // Réglages du serveur
    // -----------------------------------------------------------------------
    async fn edit(&self, id: &str, f: impl FnOnce(&mut ServerConfig)) -> Result<()> {
        self.0.with(id, |s| f(&mut s.cfg))?;
        self.0.touch();
        self.save().await
    }

    pub async fn rename(&self, id: &str, name: &str) -> Result<()> {
        let n = server_name(name)?;
        self.edit(id, |c| c.name = n).await
    }

    pub async fn set_ram(&self, id: &str, mb: u64) -> Result<()> {
        let mb = Self::check_ram(mb)?;
        self.edit(id, |c| c.ram_mb = mb).await
    }

    pub async fn set_port(&self, id: &str, port: u16) -> Result<()> {
        self.must_be_stopped(id, tr!("Arrête le serveur avant de changer son port."))?;
        if port < 1024 {
            bail!("Le port doit être un nombre entre 1024 et 65535."; "La valeur habituelle de Minecraft est 25565.");
        }
        if self.list().iter().any(|s| s.cfg.id != id && s.cfg.port == port) {
            bail!("Le port {0} est déjà attribué à un autre de tes serveurs.", port; "Choisis un autre port.");
        }
        if !system::port_free(port) {
            bail!("Le port {0} est déjà utilisé par un autre programme.", port; "Choisis un autre port.");
        }
        let c = self.cfg(id)?;
        blocking(move || props::apply(&c.dir, &props::secure_defaults(port, c.network))).await?;
        self.edit(id, |c| c.port = port).await
    }

    pub async fn set_network(&self, id: &str, mode: NetworkMode) -> Result<()> {
        if mode == NetworkMode::Playit {
            if !self.settings().playit_enabled {
                bail!("playit.gg est désactivé."; "Active-le d'abord dans les Paramètres.");
            }
            if !self.view(id)?.whitelist {
                bail!("La whitelist est désactivée."; "Réactive-la avant de passer en mode playit : un serveur ouvert sur Internet doit avoir une whitelist.");
            }
        }
        self.edit(id, |c| c.network = mode).await
    }

    pub async fn set_whitelist(&self, id: &str, on: bool) -> Result<()> {
        let v = self.view(id)?;
        if !on && v.cfg.network == NetworkMode::Playit {
            bail!("La whitelist ne peut pas être coupée quand le serveur est ouvert sur Internet (playit)."; "Repasse le serveur en mode local pour la couper.");
        }
        if !on && v.network_pending == Some(true) {
            bail!("Ce serveur est encore accessible depuis ton réseau local."; "Redémarre le serveur pour appliquer les changements.");
        }
        let dir = v.cfg.dir;
        blocking(move || props::apply(&dir, &[("white-list", on.to_string()), ("enforce-whitelist", on.to_string())])).await?;
        let proc = self.0.with(id, |s| { s.whitelist = on; s.proc.clone().filter(|p| p.alive()) })?;
        if let Some(p) = proc { p.send(if on { "whitelist on" } else { "whitelist off" })?; }
        self.0.say(id, if on { tr!("Whitelist activée : seuls les joueurs ajoutés peuvent entrer.") } else { tr!("Whitelist désactivée : tout joueur qui connaît l'adresse peut entrer.") });
        Ok(())
    }

    async fn reread_whitelist(&self, id: &str) -> Result<()> {
        let c = self.cfg(id)?;
        let on = blocking(move || Ok(whitelist_on(&c))).await?;
        self.0.with(id, |s| s.whitelist = on)?;
        self.0.touch();
        Ok(())
    }

    pub async fn duplicate(&self, id: &str, name: &str) -> Result<String> {
        let name = server_name(name)?;
        self.must_be_stopped(id, tr!("Arrête le serveur avant de le dupliquer."))?;
        let _busy = self.exclusive(id)?;
        let mut c = self.cfg(id)?;
        let from = c.dir.clone();
        let taken: Vec<u16> = self.list().iter().map(|s| s.cfg.port).collect();
        c.id = new_id();
        c.dir = self.0.paths.servers.join(format!("{}-{}", folder_name(&name), &c.id[..8]));
        (c.name, c.port, c.firewall, c.created_at, c.last_backup_at) = (name, system::free_port(&taken)?, None, now_iso(), None);
        // Une copie ne redémarre pas et ne publie pas sur Discord à la place de l'original.
        c.schedule.clear();
        c.discord = None;
        self.0.step(id)(tr!("Copie du serveur"), None);
        let copy = c.clone();
        blocking(move || {
            let done = copy_dir(&from, &copy.dir, &backups::excluded).and_then(|()| props::apply(&copy.dir, &props::secure_defaults(copy.port, copy.network)));
            if done.is_err() { let _ = remove_dir(&copy.dir); }
            done
        })
        .await?;
        let new = c.id.clone();
        self.insert(c);
        self.save().await?;
        Ok(new)
    }

    /// Backup obligatoire, puis dossier mis à la corbeille. Les backups sont gardés, le dernier est épinglé.
    pub async fn remove(&self, id: &str) -> Result<()> {
        self.must_be_stopped(id, tr!("Arrête le serveur avant de le supprimer."))?;
        let _busy = self.exclusive(id)?;
        let c = self.cfg(id)?;
        self.0.status(id, Status::BackingUp);
        let done = async {
            let r = Request { kind: backups::Kind::BeforeDelete, label: tr!("Avant suppression"), note: String::new(), scope: Scope::Full };
            let mut m = self.0.backups.create(&c, r, None, self.0.step(id)).await.map_err(|e| {
                err!("Suppression annulée : le backup de sécurité a échoué ({0}).", e.message; "Règle le problème de backup (disque, place libre) puis réessaie. Rien n'a été supprimé.")
            })?;
            m.pinned = true;
            self.0.backups.update(&m)?;
            let dir = c.dir.clone();
            let gone = tokio::task::spawn_blocking(move || !dir.exists() || trash::delete(&dir).is_ok()).await?;
            if !gone {
                bail!("Le dossier du serveur n'a pas pu être mis à la corbeille : le serveur est conservé."; "Ferme les programmes qui utilisent les fichiers du serveur, puis réessaie.");
            }
            Ok(())
        }
        .await;
        if done.is_err() {
            self.0.status(id, Status::Stopped);
            return done;
        }
        if c.firewall.is_some() {
            // Sans gravité si la fenêtre Windows est refusée : la règle vise un java.exe et un port précis.
            let _ = system::remove_from_firewall(id).await;
        }
        self.0.lock().servers.remove(id);
        self.0.touch();
        self.save().await
    }

    // -----------------------------------------------------------------------
    // Joueurs
    // -----------------------------------------------------------------------
    pub fn players(&self, id: &str) -> Result<Players> {
        let v = self.view(id)?;
        let read = |f: &str| -> Vec<Value> { fs_safe::read_json(&v.cfg.dir.join(f)).ok().flatten().unwrap_or_default() };
        let text = |e: &Value, k: &str, n: usize| e[k].as_str().map(|s| s.chars().filter(|c| !c.is_control()).take(n).collect::<String>());
        let names = |f: &str| read(f).iter().filter_map(|e| text(e, "name", 32)).collect();
        Ok(Players {
            allowed: names("whitelist.json"), ops: names("ops.json"), pending: v.cfg.pending_whitelist.clone(), online: v.players,
            banned: read("banned-players.json").iter().filter_map(|e| Some((text(e, "name", 32)?, text(e, "reason", 200).unwrap_or_default()))).collect(),
        })
    }

    /// Serveur allumé : commandes officielles. Éteint : ajouts gardés pour le prochain démarrage, retraits faits dans les fichiers.
    pub async fn player(&self, id: &str, act: Act, name: &str, reason: &str) -> Result<()> {
        let p = player(name)?;
        let why: String = note(reason).chars().take(100).collect::<String>().trim().into();
        if matches!(act, Act::Allow | Act::Disallow) {
            self.0.with(id, |s| s.cfg.pending_whitelist.retain(|x| !x.eq_ignore_ascii_case(&p)))?;
        }
        if let Some(proc) = self.0.with(id, |s| s.proc.clone().filter(|_| s.ready()))? {
            let c = match act {
                Act::Allow => format!("whitelist add {p}"),
                Act::Disallow => format!("whitelist remove {p}"),
                Act::Op => format!("op {p}"),
                Act::Deop => format!("deop {p}"),
                Act::Kick => format!("kick {p} {why}"),
                Act::Ban => format!("ban {p} {why}"),
                Act::Pardon => format!("pardon {p}"),
            };
            proc.send(&c)?;
            self.track_op(id, &c);
            tokio::time::sleep(Duration::from_millis(1200)).await; // le serveur écrit ses fichiers
            self.0.touch();
            return self.save().await;
        }
        let file = match act {
            Act::Allow => {
                self.0.with(id, |s| { s.cfg.pending_whitelist.push(p.clone()); s.cfg.pending_whitelist.truncate(200); })?;
                self.0.say(id, tr!("{0} sera ajouté à la whitelist au prochain démarrage.", p));
                return self.save().await;
            }
            Act::Disallow => "whitelist.json",
            Act::Deop => "ops.json",
            Act::Pardon => "banned-players.json",
            _ => bail!("Le serveur doit être allumé pour cette action."; "Démarre le serveur : il retrouvera lui-même le compte Minecraft du joueur."),
        };
        let f = self.cfg(id)?.dir.join(file);
        let n = vec![p.clone()];
        blocking(move || remove_names(&f, &n)).await?;
        self.0.say(id, tr!("{0} retiré de {1}.", p, file));
        self.save().await
    }

    // -----------------------------------------------------------------------
    // Fichiers et réglages du jeu
    // -----------------------------------------------------------------------
    pub fn files(&self, id: &str, rel: &str) -> Result<Vec<FileEntry>> {
        let dir = confined(&self.cfg(id)?.dir, rel)?;
        let Ok(l) = std::fs::read_dir(&dir) else { bail!("Dossier introuvable."; "Reviens au dossier parent.") };
        let mut out: Vec<FileEntry> = l.flatten().filter_map(|e| {
            let name = e.file_name().into_string().ok().filter(|n| n != system::RUNTIME_DIR)?;
            let m = std::fs::symlink_metadata(e.path()).ok().filter(|m| !fs_safe::is_link(m))?;
            let small = m.is_file() && m.len() <= MAX_EDIT;
            let x = extension(&name);
            let editable = small && EDITABLE.contains(&x.as_str());
            Some(FileEntry { dir: m.is_dir(), size: if m.is_file() { m.len() } else { 0 }, editable, viewable: editable || (small && READABLE.contains(&x.as_str())), name })
        }).collect();
        out.sort_by_key(|e| (!e.dir, e.name.to_lowercase()));
        Ok(out)
    }

    pub fn read_file(&self, id: &str, rel: &str) -> Result<String> {
        let f = confined(&self.cfg(id)?.dir, rel)?;
        let x = extension(rel);
        if !EDITABLE.contains(&x.as_str()) && !READABLE.contains(&x.as_str()) {
            bail!("Ce type de fichier ne peut pas être ouvert ici."; "Seuls les fichiers de configuration et les journaux s'ouvrent dans l'éditeur.");
        }
        let Some(m) = std::fs::metadata(&f).ok().filter(|m| m.is_file()) else { bail!("Fichier introuvable."; "Actualise la liste.") };
        if m.len() > MAX_EDIT {
            bail!("Fichier trop gros pour l'éditeur (plus de 1 Mo)."; "Ouvre le dossier du serveur pour le consulter.");
        }
        let b = std::fs::read(&f)?;
        match String::from_utf8(b) {
            Ok(s) if !s.contains('\0') => Ok(s),
            _ => bail!("Ce fichier n'est pas du texte."; "Il ne peut pas être ouvert dans l'éditeur."),
        }
    }

    pub async fn write_file(&self, id: &str, rel: &str, text: String) -> Result<()> {
        let f = confined(&self.cfg(id)?.dir, rel)?;
        let x = extension(rel);
        if !EDITABLE.contains(&x.as_str()) || !f.is_file() {
            bail!("Ce type de fichier ne peut pas être modifié ici."; "Seuls les fichiers de configuration sont modifiables.");
        }
        if text.len() as u64 > MAX_EDIT || text.contains('\0') {
            bail!("Contenu trop gros (plus de 1 Mo)."; "Raccourcis le fichier.");
        }
        if x == "json" && serde_json::from_str::<Value>(&text).is_err() {
            bail!("Ce JSON n'est pas valide : le fichier n'a pas été enregistré."; "Vérifie les virgules, guillemets et accolades.");
        }
        let short: String = rel.chars().take(120).collect();
        self.deploy(id, deployments::Kind::Config, tr!("Modification de {0}", short), Scope::Configs, true, async {
            blocking(move || write_atomic(&f, text.as_bytes())).await?;
            Ok(vec![tr!("{0} modifié", short)])
        }).await?;
        self.reread_whitelist(id).await
    }

    /// Réglages présents dans le fichier de CETTE version de Minecraft, avec leur valeur.
    pub fn fields(&self, id: &str) -> Result<Vec<(&'static Field, String)>> {
        let p = Properties::read(&self.cfg(id)?.dir);
        Ok(FIELDS.iter().filter_map(|f| Some((f, p.get(f.key)?))).collect())
    }

    pub async fn set_fields(&self, id: &str, values: Vec<(String, String)>) -> Result<()> {
        let dir = self.cfg(id)?.dir;
        let now = Properties::read(&dir);
        let (mut set, mut log) = (vec![], vec![]);
        for (k, v) in values {
            let Some(f) = FIELDS.iter().find(|f| f.key == k) else { bail!("Le réglage « {0} » ne peut pas être modifié ici.", k; "Les réglages de sécurité sont imposés par l'application.") };
            let Some(old) = now.get(f.key) else { bail!("Le réglage « {0} » n'existe pas dans cette version de Minecraft.", tr_key(f.label); "Démarre le serveur une première fois pour générer tous ses réglages.") };
            check_field(f, &v)?;
            if old != v {
                let show = |s: &str| if s.is_empty() { tr!("(vide)") } else { s.into() };
                log.push(format!("{} : {} → {}", f.key, show(&old), show(&v)));
                set.push((f.key, v));
            }
        }
        if set.is_empty() { return Ok(()); }
        self.deploy(id, deployments::Kind::Config, tr!("Réglages du serveur"), Scope::Configs, true, async {
            blocking(move || props::apply(&dir, &set)).await?;
            Ok(log)
        }).await?;
        let on = self.view(id)?.alive;
        self.0.say(id, if on { tr!("Réglages enregistrés : ils s'appliquent au prochain redémarrage.") } else { tr!("Réglages enregistrés.") });
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Changements annulables : backup avant (sinon rien n'est fait), changement, point de sauvegarde après
    // -----------------------------------------------------------------------
    pub(crate) async fn deploy(&self, id: &str, kind: deployments::Kind, summary: String, scope: Scope, live: bool, apply: impl Future<Output = Result<Vec<String>>>) -> Result<()> {
        if !live {
            self.must_be_stopped(id, tr!("Arrête le serveur avant ce changement."))?;
        }
        let _busy = self.exclusive(id)?;
        let cfg = self.cfg(id)?;
        let was = self.0.with(id, |s| s.status)?;
        let on = self.view(id)?.alive;
        if !on { self.0.status(id, Status::BackingUp); }
        let done = async {
            let step = self.0.step(id);
            let part = |label: String| { let s = step.clone(); std::sync::Arc::new(move |t: String, r| s(crate::text::tf(&label, &[&t]), r)) as backups::Step };
            let req = |label| Request { kind: backups::Kind::Deployment, label, note: String::new(), scope };
            let before = self.0.backups.create(&cfg, req(tr!("Avant : {0}", summary)), None, part("Backup avant changement — {0}".into())).await.map_err(|e| {
                err!("Changement annulé : le backup de sécurité a échoué ({0}).", e.message; "Règle le problème de backup (disque branché, place libre) puis réessaie. Rien n'a été modifié.")
            })?;
            let mut r = Record::new(kind, &summary, scope);
            (r.before, r.size_bytes) = (Some(before.id), before.size_bytes);
            let full = scope == Scope::Full;
            let made = async {
                let state = self.file_state(id, full).await?;
                let log = apply.await?;
                self.adopt(id, state, full).await?;
                Ok::<_, Error>(log)
            }
            .await;
            match made {
                Err(e) => {
                    (r.status, r.start_check, r.error) = (Outcome::Failed, Check::None, Some(e.message.chars().take(300).collect()));
                    self.0.deployments.add(id, r)?;
                    self.0.say(id, tr!("Le changement « {0} » a échoué. Tu peux revenir à l'état d'avant en un clic (onglet Monde › Déploiements).", summary));
                    Err(e)
                }
                Ok(log) => {
                    let cfg = self.cfg(id)?;
                    if let Ok(m) = self.0.backups.create(&cfg, req(tr!("Après : {0}", summary)), None, part("Point de sauvegarde — {0}".into())).await {
                        (r.after, r.size_bytes) = (Some(m.id), m.size_bytes);
                    }
                    r.changes = log;
                    self.0.deployments.add(id, r)?;
                    self.prune(id)
                }
            }
        }
        .await;
        self.0.with(id, |s| if !s.alive() { s.status = if was == Status::Crashed { was } else { Status::Stopped } })?;
        self.0.touch();
        done
    }

    /// Un changement peut être annulé tant que le backup d'avant existe.
    pub fn deployments(&self, id: &str) -> Result<Vec<(Record, bool)>> {
        let kept: HashSet<String> = self.0.backups.list(id)?.into_iter().map(|b| b.id).collect();
        Ok(self.0.deployments.list(id).into_iter().map(|d| { let ok = d.before.as_ref().is_some_and(|b| kept.contains(b)); (d, ok) }).collect())
    }

    pub fn note_deployment(&self, id: &str, dep: &str, text: &str) -> Result<()> {
        self.0.deployments.update(id, |d| if d.id == dep { d.note = note(text) })
    }

    pub async fn rollback(&self, id: &str, dep: &str) -> Result<()> {
        let list = self.0.deployments.list(id);
        let Some((r, before)) = list.iter().find(|d| d.id == dep).and_then(|d| Some((d, d.before.clone()?))) else {
            bail!("Ce déploiement n'a pas d'état précédent à restaurer."; "Choisis un autre déploiement ou un backup.")
        };
        match r.scope {
            Scope::Full => self.restore(id, &before).await?,
            Scope::Configs => { self.restore_parts(id, &before, &[Part::Configs]).await?; }
        }
        // Une restauration complète annule aussi les changements faits après celui-ci.
        self.0.deployments.update(id, |d| if d.id == r.id || (r.scope == Scope::Full && d.at >= r.at && d.status == Outcome::Ok) { d.status = Outcome::RolledBack })?;
        self.0.say(id, tr!("Retour à l'état d'avant « {0} » effectué.", r.summary));
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Backups
    // -----------------------------------------------------------------------
    pub fn backup_list(&self, id: &str) -> Result<Vec<Meta>> {
        self.0.backups.list(id)
    }

    pub async fn backup(&self, id: &str, text: &str, scheduled: bool) -> Result<Meta> {
        let _busy = self.exclusive(id)?;
        let cfg = self.cfg(id)?;
        let (was, proc) = self.0.with(id, |s| (s.status, s.proc.clone().filter(|_| s.ready())))?;
        self.0.status(id, Status::BackingUp);
        let (kind, label) = if scheduled { (backups::Kind::Scheduled, tr!("Backup programmé")) } else { (backups::Kind::Manual, tr!("Backup manuel")) };
        let r = self.0.backups.create(&cfg, Request { kind, label, note: note(text), scope: Scope::Full }, proc, self.0.step(id)).await;
        self.0.with(id, |s| {
            s.status = match (s.alive(), s.ready()) { (true, true) => Status::Running, (true, _) => was, _ if was == Status::Crashed => was, _ => Status::Stopped };
            if let Ok(m) = &r { s.cfg.last_backup_at = Some(m.created_at.clone()); }
        })?;
        self.0.touch();
        let m = r?;
        self.0.say(id, tr!("Backup créé ({0} fichiers, empreinte SHA-256 {1}…).", m.file_count, &m.sha256[..12]));
        self.prune(id)?;
        self.save().await?;
        Ok(m)
    }

    /// Les plus anciens non épinglés, au-delà du nombre choisi. Trois comptes séparés : ceux demandés par l'utilisateur
    /// (à la main ou programmés), ceux faits autour d'un changement, et ceux de configuration. Quelques mods ajoutés ne
    /// doivent jamais faire disparaître un backup que l'utilisateur a fait lui-même.
    fn prune(&self, id: &str) -> Result<()> {
        let keep = self.settings().retention;
        let all = self.0.backups.list(id)?;
        let group = |m: &Meta| match (m.scope, m.kind) {
            (Scope::Configs, _) => 0,
            (_, backups::Kind::Manual | backups::Kind::Scheduled) => 1,
            _ => 2,
        };
        for g in 0..3 {
            for m in all.iter().filter(|m| !m.pinned && group(m) == g).skip(keep) {
                let _ = self.0.backups.remove(m);
            }
        }
        Ok(())
    }

    pub async fn verify(&self, id: &str, backup: &str) -> Result<usize> {
        let (me, m) = (self.clone(), self.0.backups.get(id, backup)?);
        blocking(move || me.0.backups.verify(&m)).await
    }

    pub fn annotate(&self, id: &str, backup: &str, text: &str, pinned: bool) -> Result<()> {
        let mut m = self.0.backups.get(id, backup)?;
        (m.note, m.pinned) = (note(text), pinned);
        self.0.backups.update(&m)
    }

    pub fn delete_backup(&self, id: &str, backup: &str) -> Result<()> {
        self.0.backups.remove(&self.0.backups.get(id, backup)?)
    }

    async fn safety(&self, id: &str, label: String, scope: Scope, kind: backups::Kind) -> Result<()> {
        self.0.status(id, Status::Restoring);
        let r = self.0.backups.create(&self.cfg(id)?, Request { kind, label, note: String::new(), scope }, None, self.0.step(id)).await;
        r.map(drop).map_err(|e| err!("Opération annulée : le backup de l'état actuel a échoué ({0}).", e.message; "Règle le problème de backup (disque, place libre) puis réessaie. Rien n'a été modifié."))
    }

    pub async fn restore(&self, id: &str, backup: &str) -> Result<()> {
        self.must_be_stopped(id, tr!("Arrête le serveur avant de restaurer un backup."))?;
        let m = self.0.backups.get(id, backup)?;
        if m.scope == Scope::Configs {
            return self.restore_parts(id, backup, &[Part::Configs]).await.map(drop);
        }
        let _busy = self.exclusive(id)?;
        let done = async {
            self.safety(id, tr!("Avant restauration"), Scope::Full, backups::Kind::BeforeRestore).await?;
            let (me, dir, step, mm) = (self.clone(), self.cfg(id)?.dir, self.0.step(id), m.clone());
            let old = blocking(move || me.0.backups.restore(&mm, &dir, &step)).await?;
            // Version, Java et lancement viennent du backup ; nom, dossier et port restent ceux d'aujourd'hui.
            self.0.with(id, |s| {
                let c = &mut s.cfg;
                (c.kind, c.mc_version, c.loader_version, c.java_major, c.launch) = (old.kind, old.mc_version, old.loader_version, old.java_major, old.launch);
                c.hybrid = old.hybrid.filter(|h| ["arclight-server.jar", "youer-server.jar"].contains(&h.jar.as_str()));
                (c.last_plugins, c.last_ready_at) = (vec![], None);
            })?;
            self.refresh_references(id).await?;
            self.after_restore(id).await?;
            self.0.say(id, tr!("Backup du {0} restauré. L'état précédent a été sauvegardé (« Avant restauration »).", m.created_at.get(..16).unwrap_or("").replace('T', " ")));
            Ok(())
        }
        .await;
        self.0.status(id, Status::Stopped);
        done
    }

    async fn after_restore(&self, id: &str) -> Result<()> {
        let c = self.cfg(id)?;
        blocking(move || props::apply(&c.dir, &props::secure_defaults(c.port, c.network))).await?;
        self.reread_whitelist(id).await?;
        self.save().await
    }

    pub async fn restore_parts(&self, id: &str, backup: &str, parts: &[Part]) -> Result<usize> {
        self.must_be_stopped(id, tr!("Arrête le serveur avant de restaurer."))?;
        let only_configs = parts.iter().all(|p| *p == Part::Configs);
        if parts.is_empty() || parts.contains(&Part::Server) {
            bail!("Choisis ce qu'il faut restaurer."; "Monde, mods/plugins ou configs.");
        }
        let m = self.0.backups.get(id, backup)?;
        if m.scope == Scope::Configs && !only_configs {
            bail!("Ce backup ne contient que les configurations."; "Choisis un backup complet pour restaurer le monde ou les mods.");
        }
        let _busy = self.exclusive(id)?;
        let done = async {
            self.safety(id, tr!("Avant restauration partielle"), if only_configs { Scope::Configs } else { Scope::Full }, backups::Kind::BeforeRestore).await?;
            let state = self.file_state(id, true).await?;
            let (me, dir, step, p) = (self.clone(), self.cfg(id)?.dir, self.0.step(id), parts.to_vec());
            let n = blocking(move || me.0.backups.restore_parts(&m, &dir, &p, &step)).await?;
            self.after_restore(id).await?;
            self.adopt(id, state, true).await?;
            if parts.contains(&Part::Mods) { self.edit(id, |c| (c.last_plugins, c.last_ready_at) = (vec![], None)).await?; }
            self.0.say(id, tr!("Restauration partielle : {0} fichier(s) remis.", n));
            Ok(n)
        }
        .await;
        self.0.status(id, Status::Stopped);
        done
    }

    // -----------------------------------------------------------------------
    // Imports
    // -----------------------------------------------------------------------
    fn staging(&self) -> PathBuf {
        self.0.paths.servers.join(".travail").join(format!("import-{}", random_hex(4)))
    }

    /// Remplace le monde par celui d'une archive.
    pub async fn import_map(&self, id: &str, zip: PathBuf) -> Result<()> {
        self.must_be_stopped(id, tr!("Arrête le serveur avant d'importer une map."))?;
        let _busy = self.exclusive(id)?;
        let done = async {
            self.safety(id, tr!("Avant import de map"), Scope::Full, backups::Kind::BeforeImport).await?;
            let (work, dir, step) = (self.staging(), self.cfg(id)?.dir, self.0.step(id));
            let level = blocking(move || {
                let r = (|| {
                    archive::extract(&zip, &work, &archive::LIMITS, &|r| step(tr!("Extraction protégée de l'archive"), Some(r)))?;
                    let Some(found) = world_root(&work, 3) else { bail!("Aucun monde Minecraft trouvé dans cette archive (pas de fichier level.dat)."; "Choisis le .zip d'un dossier de sauvegarde Minecraft.") };
                    let level = ac::level_name(&dir);
                    for d in [level.clone(), format!("{level}_nether"), format!("{level}_the_end")] { remove_dir(&dir.join(d))?; }
                    copy_dir(&found, &dir.join(&level), &backups::excluded)?;
                    Ok(level)
                })();
                let _ = remove_dir(&work);
                r
            }).await?;
            self.0.say(id, tr!("Map importée dans « {0} ». L'ancien monde est dans le backup « Avant import de map ».", level));
            self.prune(id)
        }
        .await;
        self.0.status(id, Status::Stopped);
        done
    }

    /// Server pack : seuls les dossiers de contenu connus sont copiés. Jamais de script, de programme, de jar de serveur
    /// ni de réglage de sécurité.
    pub async fn import_pack(&self, id: &str, zip: PathBuf) -> Result<(usize, Vec<String>)> {
        let name: String = zip.file_name().unwrap_or_default().to_string_lossy().chars().take(80).collect();
        let out = std::sync::Mutex::new((0, vec![]));
        self.deploy(id, deployments::Kind::Pack, tr!("Import du server pack {0}", name), Scope::Full, false, async {
            let (work, dir, step) = (self.staging(), self.cfg(id)?.dir, self.0.step(id));
            let r = blocking(move || {
                let r = (|| {
                    archive::extract(&zip, &work, &archive::LIMITS, &|r| step(tr!("Extraction protégée de l'archive"), Some(r)))?;
                    copy_pack(&work, &dir)
                })();
                let _ = remove_dir(&work);
                r
            }).await?;
            let mut log = vec![tr!("{0} fichier(s) copié(s)", r.0)];
            if !r.1.is_empty() { log.push(tr!("ignorés : {0}", r.1.iter().take(20).cloned().collect::<Vec<_>>().join(", "))); }
            log.iter().for_each(|l| self.0.say(id, l.clone()));
            *out.lock().unwrap() = r;
            Ok(log)
        }).await?;
        Ok(out.into_inner().unwrap())
    }

    /// Icône PNG de 64 × 64 déjà préparée par l'interface.
    pub fn set_icon(&self, id: &str, png: &[u8]) -> Result<()> {
        if png.len() > 512 << 10 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            bail!("Image invalide."; "Choisis une image PNG ou JPEG.");
        }
        write_atomic(&self.cfg(id)?.dir.join("server-icon.png"), png)?;
        self.0.say(id, tr!("Icône du serveur modifiée (visible après redémarrage)."));
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Mods et plugins
    // -----------------------------------------------------------------------
    pub fn target(&self, id: &str, kind: Option<Kind>) -> Result<Target> {
        Target::of(&self.cfg(id)?, kind)
    }

    pub async fn installed(&self, id: &str, kind: Option<Kind>, updates: bool) -> Result<Vec<Installed>> {
        let c = self.cfg(id)?;
        content::installed(&c.dir, &Target::of(&c, kind)?, updates).await
    }

    /// Ce que l'installation va faire. Rien n'est installé ici.
    pub async fn plan(&self, id: &str, project: &str, kind: Option<Kind>) -> Result<Plan> {
        let c = self.cfg(id)?;
        let t = Target::of(&c, kind)?;
        let main = content::choose(&t, project).await?;
        let here = content::installed(&c.dir, &t, false).await?;
        let have: HashSet<&str> = here.iter().filter_map(|i| i.project.as_deref()).collect();
        // Deux fichiers du même mod empêchent le serveur de démarrer.
        if have.contains(main.project.as_str()) {
            bail!("« {0} » est déjà installé.", main.title; "Utilise « Mettre à jour » ou supprime l'ancien fichier.");
        }
        let (mut deps, mut missing): (Vec<Choice>, Vec<String>) = (vec![], vec![]);
        // Dépendances des dépendances comprises.
        let mut queue: VecDeque<String> = main.needs.iter().cloned().collect();
        let mut seen = HashSet::from([main.project.clone()]);
        while let Some(d) = queue.pop_front() {
            if have.contains(d.as_str()) || seen.contains(&d) { continue; }
            if seen.len() > 40 { missing.push(d); continue; } // refusé plutôt qu'installé à moitié
            seen.insert(d.clone());
            match content::choose(&t, &d).await {
                Ok(v) if v.project != d && (have.contains(v.project.as_str()) || seen.contains(&v.project)) => {}
                Ok(v) => { seen.insert(v.project.clone()); queue.extend(v.needs.iter().cloned()); deps.push(v); }
                Err(_) => missing.push(d),
            }
        }
        let refused: HashSet<&String> = std::iter::once(&main).chain(&deps).flat_map(|c| &c.refuses).collect();
        let conflicts = here.iter().filter(|i| i.project.as_ref().is_some_and(|p| refused.contains(p))).map(|i| i.label().to_owned()).collect();
        let risks = std::iter::once(&main).chain(&deps).flat_map(content::risks).collect();
        Ok(Plan { main, deps, missing, conflicts, risks })
    }

    pub async fn install_content(&self, id: &str, project: &str, kind: Option<Kind>) -> Result<()> {
        let t = self.target(id, kind)?;
        let p = self.plan(id, project, kind).await?;
        if !p.missing.is_empty() {
            bail!("« {0} » a besoin d'autres mods/plugins introuvables pour cette version.", p.main.title; "Choisis une autre version de Minecraft ou un autre mod/plugin.");
        }
        if !p.conflicts.is_empty() {
            bail!("« {0} » est incompatible avec : {1}.", p.main.title, p.conflicts.join(", "); "Supprime d'abord le contenu incompatible.");
        }
        let label = tr!("Ajout de {0} {1}", p.main.title, p.main.version);
        self.deploy(id, deployments::Kind::ModAdd, label, Scope::Full, false, async {
            let (dir, step) = (self.cfg(id)?.dir, self.0.step(id));
            let mut log = vec![];
            for c in p.deps.iter().chain([&p.main]) {
                content::fetch(&dir, &t, c, &|r| step(tr!("Téléchargement de {0}", c.file), r)).await?;
                log.push(tr!("+ {0} ({1} {2}, SHA-512 vérifié)", c.file, c.title, c.version));
            }
            Ok(log)
        }).await
    }

    fn content_file(&self, id: &str, file: &str, kind: Option<Kind>) -> Result<PathBuf> {
        let c = self.cfg(id)?;
        let dir = c.dir.join(Target::of(&c, kind)?.kind.dir());
        let p = dir.join(file);
        if !content::valid_file(file) || !is_inside(&dir, &p) || !p.is_file() {
            bail!("Fichier introuvable."; "Actualise la liste.");
        }
        Ok(p)
    }

    pub async fn update_content(&self, id: &str, file: &str, kind: Option<Kind>) -> Result<()> {
        let p = self.content_file(id, file, kind)?;
        let t = self.target(id, kind)?;
        let Some(u) = self.installed(id, kind, true).await?.into_iter().find(|i| i.file == file).and_then(|i| i.update) else {
            bail!("Aucune mise à jour disponible pour ce fichier."; "Actualise la liste.")
        };
        self.deploy(id, deployments::Kind::ModUpdate, tr!("Mise à jour de {0} → {1}", u.title, u.version), Scope::Full, false, async {
            // L'ancien est mis de côté d'abord : beaucoup de projets gardent le même nom d'une version à l'autre.
            let aside = fs_safe::sibling(&p, "remplace");
            std::fs::rename(&p, &aside)?;
            let (dir, step) = (self.cfg(id)?.dir, self.0.step(id));
            let new = content::fetch(&dir, &t, &u, &|r| step(tr!("Téléchargement de {0}", u.file), r)).await.and_then(|new| {
                // Désactivé avant, désactivé après.
                if file.ends_with(".disabled") { std::fs::rename(&new, fs_safe::sibling(&new, "disabled"))?; }
                Ok(())
            });
            if let Err(e) = new { std::fs::rename(&aside, &p)?; return Err(e); }
            std::fs::remove_file(&aside)?;
            Ok(vec![format!("- {file}"), tr!("+ {0} (SHA-512 vérifié)", u.file)])
        }).await
    }

    pub async fn remove_content(&self, id: &str, file: &str, kind: Option<Kind>) -> Result<()> {
        let p = self.content_file(id, file, kind)?;
        let key = self.content_key(id, &p)?;
        self.deploy(id, deployments::Kind::ModRemove, tr!("Suppression de {0}", file), Scope::Full, false, async {
            std::fs::remove_file(&p)?;
            self.0.with(id, |s| { s.cfg.disabled_refs.get_or_insert_default().remove(&key); s.suspects.retain(|x| x.file != file); })?;
            Ok(vec![format!("- {file}")])
        }).await
    }

    /// Clé d'un mod ou plugin dans les empreintes, actif ou désactivé.
    fn content_key(&self, id: &str, p: &Path) -> Result<String> {
        let dir = self.cfg(id)?.dir;
        let rel = p.strip_prefix(&dir).map_err(|_| Error::technical("chemin"))?.to_string_lossy().replace('\\', "/");
        Ok(rel.strip_suffix(".disabled").unwrap_or(&rel).to_owned())
    }

    pub async fn toggle_content(&self, id: &str, file: &str, on: bool, kind: Option<Kind>) -> Result<()> {
        let p = self.content_file(id, file, kind)?;
        let base = file.strip_suffix(".disabled").unwrap_or(file);
        let to = p.with_file_name(if on { base.to_owned() } else { format!("{base}.disabled") });
        if to == p { return Ok(()); }
        if to.exists() {
            bail!("Un fichier du même nom existe déjà."; "Supprime le doublon d'abord.");
        }
        // Désactiver puis réactiver un fichier altéré ne doit pas le faire accepter : sa référence est gardée de côté.
        let key = self.content_key(id, &p)?;
        let c = self.cfg(id)?;
        let kept = if on { c.disabled_refs.as_ref().and_then(|d| d.get(&key).cloned()) } else { c.content_snapshot.as_ref().map(|s| s.get(&key).cloned().unwrap_or_default()) };
        let label = if on { tr!("Réactivation de {0}", base) } else { tr!("Désactivation de {0}", base) };
        self.deploy(id, deployments::Kind::ModToggle, label, Scope::Full, false, async {
            std::fs::rename(&p, &to)?;
            Ok(vec![format!("{file} → {}", to.file_name().unwrap_or_default().to_string_lossy())])
        }).await?;
        if let Some(r) = kept {
            self.edit(id, |c| {
                if on {
                    c.disabled_refs.get_or_insert_default().remove(&key);
                    let s = c.content_snapshot.get_or_insert_default();
                    if r.is_empty() { s.remove(&key); } else { s.insert(key, r); }
                } else {
                    c.disabled_refs.get_or_insert_default().insert(key, r);
                }
            }).await?;
        }
        self.0.with(id, |s| s.suspects.clear())
    }

    // -----------------------------------------------------------------------
    // Version
    // -----------------------------------------------------------------------
    /// Même type, Vanilla vers Paper ou Purpur, et Paper ↔ Purpur.
    pub fn can_become(from: ServerType, to: ServerType) -> bool {
        from == to || (to.plugins() && (from == ServerType::Vanilla || from.plugins()))
    }

    pub async fn change_version(&self, id: &str, kind: ServerType, mc: &str, loader: Option<&str>) -> Result<()> {
        let c = self.cfg(id)?;
        if c.hybrid.is_some() {
            bail!("Désactive d'abord les plugins (serveur hybride) avant de changer de version."; "L'hybride est lié à une version précise de Minecraft et du loader.");
        }
        if !Self::can_become(c.kind, kind) {
            bail!("Passer de {0} à {1} n'est pas pris en charge sur un serveur existant.", c.kind.label(), kind.label(); "Crée un nouveau serveur de ce type (tu peux y importer ta map).");
        }
        if !versions::at_least(mc, &c.mc_version) {
            bail!("Revenir de Minecraft {0} à {1} n'est pas possible : un monde ne peut pas être rétrogradé sans risque de corruption.", c.mc_version, mc; "Pour revenir en arrière, restaure un backup fait avant la mise à jour (onglet Monde).");
        }
        let p = versions::resolve(kind, mc, loader).await?;
        let show = |k: ServerType, v: &str, l: &Option<String>| format!("{} {v}{}", k.label(), l.as_ref().map(|l| format!(" ({l})")).unwrap_or_default());
        let label = tr!("Passage de {0} à {1}", show(c.kind, &c.mc_version, &c.loader_version), show(p.kind, &p.mc, &p.loader));
        self.deploy(id, deployments::Kind::Version, label.clone(), Scope::Full, false, async {
            self.0.with(id, |s| (s.cfg.kind, s.cfg.mc_version, s.cfg.loader_version, s.cfg.java_major) = (p.kind, p.mc.clone(), p.loader.clone(), p.java))?;
            if let Err(e) = self.install(id, &p).await {
                // La fiche redevient celle d'avant ; les fichiers se retrouvent avec « Revenir en arrière ».
                self.0.with(id, |s| { let keep = s.cfg.security_alerts.clone(); s.cfg = c.clone(); s.cfg.security_alerts = keep; })?;
                return Err(e);
            }
            Ok(vec![label, format!("Java {}", p.java)])
        }).await
    }

    // -----------------------------------------------------------------------
    // Hybrides : toujours essayés sur une COPIE du serveur avant d'être activés
    // -----------------------------------------------------------------------
    pub async fn hybrid_offers(&self, id: &str) -> Result<Vec<hybrid::Offer>> {
        let c = self.cfg(id)?;
        hybrid::offers(c.kind, &c.mc_version).await
    }

    pub fn hybrid_test(&self, id: &str) -> Option<(String, bool)> {
        let t = self.cfg(id).ok()?.extra.get("hybridTest")?.clone();
        let at = chrono::DateTime::parse_from_rfc3339(t["at"].as_str()?).ok()?;
        ((chrono::Utc::now() - at.to_utc()).num_days() < 7).then(|| Some((t["key"].as_str()?.to_owned(), t["ok"].as_bool()?)))?
    }

    pub async fn test_hybrid(&self, id: &str, key: &str) -> Result<bool> {
        self.must_be_stopped(id, tr!("Arrête le serveur avant le test : il faut copier le monde dans un état cohérent."))?;
        let c = self.cfg(id)?;
        let b = hybrid::resolve(c.kind, &c.mc_version, key).await?;
        let _busy = self.exclusive(id)?;
        self.0.status(id, Status::Installing);
        let work = self.0.paths.servers.join(".travail").join(format!("test-hybride-{}", random_hex(4)));
        let r = self.try_hybrid(id, &c, &b, &work).await;
        let w = work.clone();
        let _ = blocking(move || remove_dir(&w)).await;
        self.0.status(id, Status::Stopped);
        let ok = r?;
        self.0.say(id, if ok { tr!("[test hybride] Réussi : le serveur démarre avec tes mods et le monde copié.") } else { tr!("[test hybride] ÉCHEC : le serveur n'a pas démarré. Regarde les dernières lignes dans la console.") });
        self.edit(id, |c| { c.extra.insert("hybridTest".into(), serde_json::json!({ "key": key, "ok": ok, "at": now_iso(), "seconds": 0, "pluginsDir": ok, "tail": [] })); }).await?;
        Ok(ok)
    }

    async fn try_hybrid(&self, id: &str, c: &ServerConfig, b: &Build, work: &Path) -> Result<bool> {
        let step = self.0.step(id);
        step(tr!("Copie du serveur et du monde pour le test"), None);
        let (from, to) = (c.dir.clone(), work.to_owned());
        blocking(move || copy_dir(&from, &to, &backups::excluded)).await?;
        let jar = format!("{}-server.jar", b.name().to_lowercase());
        download::file(&b.url, &work.join(&jar), &b.hash, b.size, &|r| step(tr!("Téléchargement de {0}", b.name()), r)).await?;
        let Some(port) = (25700..25800).find(|p| system::port_free(*p)) else { return Err(Error::new(tr!("Aucun port libre"), "")) };
        props::apply(work, &props::secure_defaults(port, NetworkMode::Localhost))?;
        if b.kind == HybridKind::Youer { hybrid::harden_youer(work)?; }
        let java = self.java(id, c.java_major).await?;
        step(tr!("Démarrage de test (le premier démarrage d'un hybride peut prendre plusieurs minutes)"), None);
        let mut a = vec![format!("-Xmx{}M", c.ram_mb), "-Dfile.encoding=UTF-8".into(), "-Dstdout.encoding=UTF-8".into()];
        a.extend(guard::jvm_args(c.kind, &c.mc_version, &self.0.paths.data.join("protection"))?);
        a.extend(["-jar".into(), jar, "nogui".into()]);
        let (p, mut rx) = Proc::start(&java, &a, work)?;
        let ready = tokio::time::timeout(Duration::from_secs(15 * 60), async {
            while let Some(e) = rx.recv().await {
                match e {
                    Event::Line(t, _) if ["ERROR", "Exception", "FATAL", "Done (", "Enabling"].iter().any(|k| t.contains(k)) => self.0.say(id, tr!("[test hybride] {0}", t.chars().take(300).collect::<String>())),
                    Event::Ready => return true,
                    Event::Exit(_) => return false,
                    _ => {}
                }
            }
            false
        }).await.unwrap_or(false);
        // Quelques secondes de plus : certains plantages arrivent juste après « Done ».
        tokio::time::sleep(Duration::from_secs(if ready { 5 } else { 0 })).await;
        let alive = p.state() == State::Running;
        p.stop(Duration::from_secs(60), |_| ()).await;
        Ok(ready && alive)
    }

    pub async fn enable_hybrid(&self, id: &str, key: &str) -> Result<()> {
        if self.hybrid_test(id) != Some((key.into(), true)) {
            bail!("Teste d'abord cette version hybride sur une copie du monde."; "Clique sur « Tester sur une copie » : ton vrai serveur n'est pas touché pendant le test.");
        }
        let c = self.cfg(id)?;
        let b = hybrid::resolve(c.kind, &c.mc_version, key).await?;
        self.deploy(id, deployments::Kind::Hybrid, tr!("Activation des plugins avec {0} {1}", b.name(), b.version), Scope::Full, false, async {
            let (jar, step) = (format!("{}-server.jar", b.name().to_lowercase()), self.0.step(id));
            let sha = download::file(&b.url, &c.dir.join(&jar), &b.hash, b.size, &|r| step(tr!("Téléchargement de {0}", b.name()), r)).await?;
            std::fs::create_dir_all(c.dir.join("plugins"))?;
            self.edit(id, |c| {
                let (launch, prev_sha, deps) = match c.hybrid.take() { Some(h) => (h.previous_launch, h.previous_sha, h.previous_deps), None => (c.launch.take(), c.launch_sha256.take(), c.launch_deps.take()) };
                c.hybrid = Some(HybridInfo { kind: b.kind, version: b.version.clone(), sha256: sha.clone(), jar: jar.clone(), previous_launch: launch, previous_sha: prev_sha, previous_deps: deps });
                (c.launch, c.launch_sha256, c.launch_deps, c.libs_sha256) = (Some(LaunchSpec::Jar { jar: jar.clone() }), Some(sha.clone()), Some(Hashes::new()), None);
            }).await?;
            Ok(vec![tr!("+ {0} (SHA-256 {1}… vérifié)", jar, &sha[..12]), tr!("dossier plugins/ activé")])
        }).await
    }

    pub async fn disable_hybrid(&self, id: &str) -> Result<()> {
        let c = self.cfg(id)?;
        let Some(h) = c.hybrid else { return Ok(()) };
        self.deploy(id, deployments::Kind::Hybrid, tr!("Désactivation de {0}", hybrid::name(h.kind)), Scope::Full, false, async {
            if fs_safe::safe_part(&h.jar) { let _ = std::fs::remove_file(c.dir.join(&h.jar)); }
            let jar = h.jar.clone();
            self.edit(id, |c| (c.hybrid, c.launch, c.launch_sha256, c.launch_deps, c.libs_sha256) = (None, h.previous_launch, h.previous_sha, h.previous_deps, None)).await?;
            Ok(vec![format!("- {jar}"), tr!("retour au lancement d'origine (le dossier plugins/ est conservé mais ignoré)")])
        }).await
    }

    // -----------------------------------------------------------------------
    // Anti-triche
    // -----------------------------------------------------------------------
    fn grim_file(&self, id: &str) -> PathBuf {
        self.0.paths.data.join("anticheat").join(format!("{id}.json"))
    }

    pub(crate) fn record_grim(&self, id: &str, mut a: GrimAlert) {
        a.at = now_iso();
        let f = self.grim_file(id);
        let mut l: Vec<GrimAlert> = fs_safe::read_json(&f).ok().flatten().unwrap_or_default();
        l.insert(0, a.clone());
        l.truncate(1000);
        let _ = fs_safe::write_json(&f, &l);
        let name = self.cfg(id).map(|c| c.name).unwrap_or_default();
        self.0.notify(tr!("Alerte anti-cheat"), format!("{name} : {} — {}", a.player, a.check), Some(id));
    }

    pub fn clear_grim(&self, id: &str) -> Result<()> {
        self.cfg(id)?;
        fs_safe::write_json(&self.grim_file(id), &Vec::<GrimAlert>::new())
    }

    pub fn anticheat(&self, id: &str) -> Result<AntiCheat> {
        let c = self.cfg(id)?;
        let w = ac::world_configs(&c.dir);
        let jar = |p: &str| std::fs::read_dir(c.dir.join("plugins")).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).find(|n| n.to_lowercase().starts_with(p) && n.to_lowercase().ends_with(".jar"));
        let (grim, core_protect) = (jar("grim"), jar("coreprotect"));
        let loaded = |n: &str| c.last_plugins.iter().any(|p| p.eq_ignore_ascii_case(n));
        let since = |k: &str| c.last_ready_at.as_deref().unwrap_or("") > c.extra.get("anticheat").and_then(|a| a[k].as_str()).unwrap_or("");
        let risky = if c.kind.mods() { content::names(&c).iter().filter(|i| ac::risky(&format!("{} {} {}", i.id.as_deref().unwrap_or(""), i.label(), i.file))).map(|i| i.label().to_owned()).collect() } else { vec![] };
        Ok(AntiCheat {
            worlds: w.overworld.is_some(), overworld: ac::read_xray(&c.dir, w.overworld.as_ref()), nether: ac::read_xray(&c.dir, w.nether.as_ref()), xray: c.kind.plugins() && c.hybrid.is_none(), xray_live: since("xrayAt"),
            grim_mode: ac::read_grim(&c.dir), grim_live: grim.is_some() && loaded("GrimAC") && since("grimAt"), core_live: core_protect.is_some() && loaded("CoreProtect"), grim, core_protect,
            alerts: fs_safe::read_json(&self.grim_file(id)).ok().flatten().unwrap_or_default(), risky,
        })
    }

    fn stamp(&self, id: &str, key: &str) -> Result<()> {
        self.0.with(id, |s| {
            let a = s.cfg.extra.entry("anticheat").or_insert_with(|| serde_json::json!({}));
            if let Some(o) = a.as_object_mut() { o.insert(key.into(), now_iso().into()); }
        })
    }

    pub async fn set_xray(&self, id: &str, mode: u8) -> Result<()> {
        let c = self.cfg(id)?;
        if !c.kind.plugins() || c.hybrid.is_some() || mode > 2 {
            bail!("L'anti-xray intégré n'existe que sur Paper et Purpur."; "Passe le serveur sur Paper.");
        }
        let w = ac::world_configs(&c.dir);
        if w.overworld.is_none() {
            bail!("Les fichiers de configuration du monde n'existent pas encore."; "Démarre le serveur une première fois, arrête-le, puis réessaie.");
        }
        let label = if mode == 0 { tr!("Désactivation de l'anti-xray") } else { tr!("Anti-xray mode {0}", mode) };
        self.deploy(id, deployments::Kind::Anticheat, label, Scope::Full, false, async {
            let log = ac::set_xray(&c.dir, &w, mode)?;
            self.stamp(id, "xrayAt")?;
            Ok(log)
        }).await
    }

    pub async fn set_grim(&self, id: &str, mode: GrimMode, threshold: u32) -> Result<()> {
        let dir = self.cfg(id)?.dir;
        let what = match mode { GrimMode::Alert => tr!("alertes uniquement"), GrimMode::Kick => tr!("expulsion automatique"), GrimMode::Ban => tr!("bannissement automatique") };
        self.deploy(id, deployments::Kind::Anticheat, format!("GrimAC : {what}"), Scope::Full, false, async {
            let log = ac::set_grim(&dir, mode, threshold)?;
            self.stamp(id, "grimAt")?;
            Ok(log)
        }).await
    }

    pub fn protections(&self, id: &str) -> Result<Protections> {
        let c = self.cfg(id)?;
        Ok(ac::read_protections(&c.dir, c.kind))
    }

    pub async fn set_protections(&self, id: &str, want: Protections) -> Result<()> {
        let c = self.cfg(id)?;
        self.deploy(id, deployments::Kind::Anticheat, tr!("Protections anti-triche"), Scope::Full, false, async { ac::write_protections(&c.dir, c.kind, &want) }).await
    }

    /// Recherche ou annulation CoreProtect. Réponse lue dans la console pendant trois secondes.
    pub async fn core_protect(&self, id: &str, rollback: bool, user: &str, time: &str, radius: &str) -> Result<Vec<String>> {
        let args = ac::core_protect(user, time, radius)?;
        let Some(p) = self.0.with(id, |s| s.proc.clone().filter(|_| s.ready()))? else { bail!("Le serveur doit être allumé."; "Démarre le serveur pour consulter ou annuler des modifications.") };
        let from = self.lines(id, 0).last().map_or(0, |l| l.seq + 1);
        p.send(&format!("co {} {args}", if rollback { "rollback" } else { "lookup" }))?;
        tokio::time::sleep(Duration::from_secs(3)).await;
        Ok(self.lines(id, from).into_iter().map(|l| l.text.split_once("]: ").map_or(l.text.clone(), |(_, t)| t.to_owned())).filter(|t| !t.trim().is_empty()).take(300).collect())
    }

    // -----------------------------------------------------------------------
    // Paramètres, Discord, planning
    // -----------------------------------------------------------------------
    pub async fn set_backups_root(&self, dir: PathBuf) -> Result<()> {
        if !dir.is_absolute() || is_inside(&self.0.paths.servers, &dir) {
            bail!("Le dossier de backup ne peut pas être dans le dossier des serveurs."; "Choisis un autre dossier (idéalement un disque externe).");
        }
        if std::fs::create_dir_all(&dir).is_err() {
            bail!("Impossible d'utiliser ce dossier."; "Vérifie que le disque est branché et que tu peux y écrire.");
        }
        self.0.backups.set_root(dir.clone());
        self.0.lock().settings.backups_root = dir;
        self.save_settings().await
    }

    pub async fn set_retention(&self, n: usize) -> Result<()> {
        if !(1..=200).contains(&n) {
            bail!("La rétention doit être comprise entre 1 et 200 backups."; "Choisis une valeur dans cet intervalle.");
        }
        self.0.lock().settings.retention = n;
        self.save_settings().await
    }

    pub async fn set_notifications(&self, on: bool) -> Result<()> {
        self.0.lock().settings.notifications = on;
        self.save_settings().await
    }

    pub async fn set_playit(&self, on: bool) -> Result<()> {
        if !on && self.list().iter().any(|s| s.alive && s.cfg.network == NetworkMode::Playit) {
            bail!("Un serveur utilise playit en ce moment."; "Arrête-le ou change son mode de connexion avant de désactiver playit.");
        }
        self.0.lock().settings.playit_enabled = on;
        self.save_settings().await
    }

    /// `url` : None = garder l'adresse actuelle, vide = tout couper.
    pub async fn set_discord(&self, id: &str, url: Option<&str>, players: bool, status: bool) -> Result<()> {
        let old = self.cfg(id)?.discord.map(|d| d.url);
        let new = match url.map(str::trim) {
            Some("") => None,
            Some(u) => Some(discord::check(u)?),
            None => Some(match old { Some(u) => u, None => discord::check("")? }),
        };
        if new.is_some() && lc_coeur::secret::seal(b"essai").is_err() {
            bail!("Stockage sécurisé indisponible : webhook non enregistré."; "Réessaie.");
        }
        self.edit(id, |c| c.discord = new.map(|url| Discord { url, players, status })).await
    }

    pub async fn test_discord(&self, id: &str, url: Option<&str>) -> Result<()> {
        let c = self.cfg(id)?;
        let u = url.map(|u| u.trim().to_owned()).filter(|u| !u.is_empty()).or(c.discord.map(|d| d.url)).unwrap_or_default();
        discord::test(&u, &tr!("✅ LocalChunk est bien connecté à ce salon pour le serveur « {0} ».", discord::escape(&c.name))).await
    }

    pub async fn set_schedule(&self, id: &str, tasks: Vec<ScheduleTask>) -> Result<()> {
        if tasks.len() > 20 {
            bail!("Trop de tâches programmées."; "20 au maximum par serveur.");
        }
        let old: BTreeMap<String, ScheduleTask> = self.cfg(id)?.schedule.into_iter().map(|t| (t.id.clone(), t)).collect();
        let mut clean = vec![];
        for mut t in tasks {
            t.days.sort_unstable();
            t.days.dedup();
            if chrono::NaiveTime::parse_from_str(&t.time, "%H:%M").is_err() || t.time.len() != 5 || t.days.is_empty() || t.days.iter().any(|d| *d > 6) {
                bail!("Tâche programmée invalide."; "Choisis au moins un jour et une heure valide (HH:MM).");
            }
            if t.id.len() != 8 || !t.id.bytes().all(|b| b.is_ascii_hexdigit()) { t.id = random_hex(4); }
            (t.last_run, t.last_result) = old.get(&t.id).map(|o| (o.last_run.clone(), o.last_result.clone())).unwrap_or_default();
            clean.push(t);
        }
        self.edit(id, |c| c.schedule = clean).await
    }

    /// Tourne tant que l'application est ouverte.
    pub async fn scheduler(self) {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            for (id, t) in self.due(chrono::Local::now().naive_local()) {
                let me = self.clone();
                tokio::spawn(async move { me.run_task(&id, t).await });
            }
        }
    }

    /// Tâches à lancer maintenant. Chacune est marquée tout de suite : jamais lancée deux fois dans la même minute.
    pub fn due(&self, now: chrono::NaiveDateTime) -> Vec<(String, ScheduleTask)> {
        use chrono::Datelike;
        let (time, stamp, day) = (now.format("%H:%M").to_string(), now.format("%Y-%m-%d %H:%M").to_string(), now.weekday().num_days_from_sunday() as u8);
        let mut out = vec![];
        for (id, s) in &mut self.0.lock().servers {
            for t in s.cfg.schedule.iter_mut().filter(|t| t.enabled && t.time == time && t.days.contains(&day) && t.last_run.as_ref() != Some(&stamp)) {
                t.last_run = Some(stamp.clone());
                out.push((id.clone(), t.clone()));
            }
        }
        out
    }

    async fn run_task(&self, id: &str, t: ScheduleTask) {
        let r = match t.kind {
            TaskKind::Backup => match self.backup(id, &tr!("Backup programmé {0}", t.time), true).await {
                Ok(_) => tr!("backup réussi"),
                Err(e) => tr!("échec : {0}", e.message),
            },
            TaskKind::Restart => self.planned_restart(id).await.unwrap_or_else(|e| tr!("échec : {0}", e.message)),
        };
        let _ = self.0.with(id, |s| if let Some(x) = s.cfg.schedule.iter_mut().find(|x| x.id == t.id) { x.last_result = Some(r.chars().take(200).collect()) });
        let what = if t.kind == TaskKind::Restart { tr!("redémarrage") } else { "backup".into() };
        self.0.say(id, tr!("Tâche programmée ({0} de {1}) : {2}", what, t.time, r));
        let _ = self.save().await;
    }

    async fn planned_restart(&self, id: &str) -> Result<String> {
        let Some(p) = self.0.with(id, |s| s.proc.clone().filter(|_| s.ready()))? else { return Ok(tr!("ignoré, le serveur était éteint")) };
        p.send(&format!("say {}", tr!("Redémarrage automatique du serveur dans 60 secondes.")))?;
        tokio::time::sleep(Duration::from_secs(50)).await;
        if p.state() != State::Running { return Ok(tr!("annulé, le serveur s'est arrêté entre-temps")); }
        p.send(&format!("say {}", tr!("Redémarrage dans 10 secondes…")))?;
        tokio::time::sleep(Duration::from_secs(10)).await;
        self.restart(id).await?;
        Ok(tr!("redémarrage effectué"))
    }
}

fn copy_pack(work: &Path, dir: &Path) -> Result<(usize, Vec<String>)> {
    let list = |d: &Path| -> Result<Vec<(String, PathBuf)>> { Ok(std::fs::read_dir(d)?.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect()) };
    let mut top = list(work)?;
    // Un seul dossier qui contient tout.
    if let [(n, p)] = &top[..]
        && p.is_dir() && !PACK_DIRS.contains(&n.to_lowercase().as_str())
    {
        top = list(&p.clone())?;
    }
    let (mut copied, mut skipped) = (0, vec![]);
    for (name, p) in top {
        let low = name.to_lowercase();
        if p.is_dir() && PACK_DIRS.contains(&low.as_str()) {
            for f in walk(&p, &|_, _| false, &mut |_| ())? {
                if blocked_name(&f.rel) || is_program(&f.abs) { skipped.push(format!("{name}/{}", f.rel)); continue; }
                let to = join_rel(&dir.join(&low), &f.rel);
                std::fs::create_dir_all(to.parent().expect("fichier dans un dossier"))?;
                // Contenu recopié, jamais les droits : aucun fichier n'arrive exécutable.
                std::io::copy(&mut std::fs::File::open(&f.abs)?, &mut std::fs::File::create(&to)?)?;
                copied += 1;
            }
        } else if p.is_file() && low == "server-icon.png" {
            std::fs::copy(&p, dir.join("server-icon.png"))?;
            copied += 1;
        } else {
            skipped.push(name);
        }
    }
    Ok((copied, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_sans_programme() {
        let d = std::env::temp_dir().join(format!("lc-pack-{}", random_hex(4)));
        for (f, c) in [("Pack/mods/a.jar", "PK"), ("Pack/mods/deguise.jar", "MZ-prog"), ("Pack/config/x.toml", "a"), ("Pack/config/run.sh", "x"), ("Pack/config/lib.so.1", "x"), ("Pack/start.bat", "x"), ("Pack/server.properties", "online-mode=false"), ("Pack/eula.txt", "x"), ("Pack/kubejs/s.js", "#!/bin/sh"), ("Pack/server-icon.png", "x")] {
            write_atomic(&join_rel(&d.join("w"), f), c.as_bytes()).unwrap();
        }
        std::fs::create_dir_all(d.join("s")).unwrap();
        let (n, mut skipped) = copy_pack(&d.join("w"), &d.join("s")).unwrap();
        skipped.sort();
        assert_eq!((n, skipped), (3, ["config/lib.so.1", "config/run.sh", "eula.txt", "kubejs/s.js", "mods/deguise.jar", "server.properties", "start.bat"].map(str::to_owned).to_vec()));
        assert!(d.join("s/mods/a.jar").is_file() && !d.join("s/server.properties").exists());
        remove_dir(&d).unwrap();
    }

    #[test]
    fn reglages_bornes() {
        let f = |k: &str| FIELDS.iter().find(|f| f.key == k).unwrap();
        assert!(check_field(f("max-players"), "20").is_ok() && check_field(f("motd"), "§6Été").is_ok());
        for (k, v) in [("max-players", "0"), ("max-players", "1e3"), ("pvp", "TRUE"), ("gamemode", "x"), ("motd", "a\nonline-mode=false"), ("view-distance", "")] {
            assert!(check_field(f(k), v).is_err(), "{k}={v}");
        }
        assert!(FIELDS.iter().all(|f| !["online-mode", "server-ip", "white-list", "enable-rcon"].contains(&f.key)));
    }
}
