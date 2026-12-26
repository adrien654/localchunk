//! Réglages du Client. Codes et identité sont chiffrés par le système, le reste est lisible.
use crate::code::{Code, Invite, clean_name, hex, parse_hex32};
use crate::host::Key;
use crate::{UserError, secret};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

const MAX_SERVERS: usize = 50;
const MAX_FILE: u64 = 1 << 20;
const NO_KEYRING: UserError = UserError::new("Stockage sécurisé indisponible.", "Active le trousseau de clés ou rejoins sans enregistrer le serveur.");

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Saved {
    pub host: String,
    pub name: String,
    /// Chiffré par le système (hexadécimal).
    code: String,
    pub last_join: Option<u64>,
}

impl Saved {
    pub fn key(&self) -> Option<Key> {
        parse_hex32(&self.host)
    }

    pub fn invite(&self) -> Option<Invite> {
        let raw = secret::open(&unhex(&self.code)?).ok()?;
        Some(Invite { host: Some(self.key()?), code: Code::parse(std::str::from_utf8(&raw).ok()?)?, name: Some(self.name.clone()) })
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Data {
    player_name: String,
    lang: Option<String>,
    identity: String,
    servers: Vec<Saved>,
    /// Le menu du premier lancement a été fermé.
    welcomed: bool,
}

pub struct Store {
    file: PathBuf,
    data: Data,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let nib = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    (b.len().is_multiple_of(2)).then(|| b.chunks_exact(2).map(|p| Some((nib(p[0])? << 4) | nib(p[1])?)).collect()).flatten()
}

/// « 2026-12-25T21:04:05.000Z » → secondes depuis 1970.
fn unix(iso: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let y = if m <= 2 { y - 1 } else { y };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * ((m + 9) % 12) + 2) / 5 + d - 1 - 719_468;
    (days * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?).try_into().ok()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Store {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("client2.json");
        let first = !file.exists();
        let read = || -> Option<Data> {
            (fs::metadata(&file).ok()?.len() <= MAX_FILE).then_some(())?;
            serde_json::from_slice(&fs::read(&file).ok()?).ok()
        };
        let mut data = read().unwrap_or_else(|| {
            // Fichier abîmé : mis de côté, jamais écrasé en silence.
            if file.exists() {
                let _ = fs::rename(&file, file.with_extension("illisible.json"));
            }
            Data::default()
        });
        if first { data = Self::from_v1(dir).unwrap_or(data); }
        data.player_name = clean_name(&data.player_name).unwrap_or_default();
        data.servers.retain(|s| s.key().is_some());
        data.servers.truncate(MAX_SERVERS);
        for s in &mut data.servers {
            s.name = clean_name(&s.name).unwrap_or_else(|| "LocalChunk".into());
        }
        let me = Self { file, data };
        if first && !me.data.servers.is_empty() { let _ = me.save(); }
        me
    }

    /// Premier lancement après la version 1.x : nom, langue et serveurs enregistrés sont repris. L'ancien fichier
    /// n'est pas modifié. L'identité d'appareil change avec le nouveau réseau.
    fn from_v1(dir: &Path) -> Option<Data> {
        let read = |f: &str| -> Option<serde_json::Value> {
            let f = dir.join(f);
            (fs::metadata(&f).ok()?.len() <= MAX_FILE).then_some(())?;
            serde_json::from_slice(&fs::read(f).ok()?).ok()
        };
        let old = read("client.json")?;
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
        let servers = old["servers"].as_array().into_iter().flatten().take(MAX_SERVERS).filter_map(|s| {
            let sealed = text(&s["code"]);
            // Anciennes versions Linux sans trousseau : code écrit en clair.
            let raw = match sealed.strip_prefix("plain:").filter(|_| cfg!(target_os = "linux")) { Some(p) => Zeroizing::new(p.as_bytes().to_vec()), None => secret::open_v1(dir, &sealed)? };
            let code = Code::parse(std::str::from_utf8(&raw).ok()?)?;
            let sealed = hex(&secret::seal(code.as_str().as_bytes()).ok()?);
            Some(Saved { host: hex(&parse_hex32(&text(&s["serverKey"]))?), name: text(&s["name"]), code: sealed, last_join: s["lastJoin"].as_str().and_then(unix) })
        });
        Some(Data { player_name: text(&old["playerName"]), lang: read("language.json").and_then(|l| l["lang"].as_str().map(str::to_owned)), identity: String::new(), servers: servers.collect(), welcomed: false })
    }

    /// Écriture complète à côté, puis remplacement : une coupure ne laisse jamais un fichier à moitié écrit.
    fn save(&self) -> Result<(), UserError> {
        let write = || -> std::io::Result<()> {
            if let Some(d) = self.file.parent() {
                fs::create_dir_all(d)?;
            }
            let tmp = self.file.with_extension("tmp");
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&serde_json::to_vec_pretty(&self.data)?)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, &self.file)
        };
        write().map_err(|_| UserError::new("Enregistrement impossible.", "Vérifie l'espace disque et les droits du dossier."))
    }

    /// Identité secrète de cet appareil. Sans stockage sécurisé, elle ne dure que cette session.
    pub fn identity(&mut self) -> Zeroizing<Key> {
        if let Some(raw) = unhex(&self.data.identity).and_then(|b| secret::open(&b).ok())
            && let Ok(k) = <Key>::try_from(raw.as_slice())
        {
            return Zeroizing::new(k);
        }
        let mut k = Zeroizing::new([0u8; 32]);
        getrandom::fill(k.as_mut()).expect("générateur aléatoire du système indisponible");
        if let Ok(s) = secret::seal(k.as_ref()) {
            self.data.identity = hex(&s);
            let _ = self.save();
        }
        k
    }

    pub fn servers(&self) -> &[Saved] {
        &self.data.servers
    }

    pub fn player_name(&self) -> &str {
        &self.data.player_name
    }

    pub fn set_player_name(&mut self, n: &str) -> Result<(), UserError> {
        let n = clean_name(n).unwrap_or_default();
        if n == self.data.player_name {
            return Ok(());
        }
        self.data.player_name = n;
        self.save()
    }

    pub fn welcomed(&self) -> bool {
        self.data.welcomed
    }

    pub fn end_welcome(&mut self) -> Result<(), UserError> {
        self.data.welcomed = true;
        self.save()
    }

    pub fn lang(&self) -> Option<&str> {
        self.data.lang.as_deref()
    }

    pub fn set_lang(&mut self, l: &str) -> Result<(), UserError> {
        self.data.lang = Some(l.into());
        self.save()
    }

    /// Serveur déjà enregistré avec ce code : son identité reste épinglée.
    pub fn pinned(&self, code: &Code) -> Option<Key> {
        self.data.servers.iter().find(|s| s.invite().is_some_and(|i| i.code == *code)).and_then(Saved::key)
    }

    pub fn remember(&mut self, host: Key, code: &Code, name: &str) -> Result<(), UserError> {
        let sealed = hex(&secret::seal(code.as_str().as_bytes()).map_err(|_| NO_KEYRING)?);
        let key = hex(&host);
        self.data.servers.retain(|s| s.host != key);
        self.data.servers.insert(0, Saved { host: key, name: clean_name(name).unwrap_or_else(|| "LocalChunk".into()), code: sealed, last_join: Some(now()) });
        self.data.servers.truncate(MAX_SERVERS);
        self.save()
    }

    pub fn forget(&mut self, host: &str) -> Result<(), UserError> {
        self.data.servers.retain(|s| s.host != host);
        self.save()
    }
}
