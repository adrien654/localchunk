//! Anti-triche : anti-xray de Paper, GrimAC, CoreProtect, et protections à cocher. L'état affiché est toujours relu
//! dans les fichiers.
use crate::model::ServerType;
use crate::props::{self, Properties};
use crate::text::Result;
use crate::yaml::{self, Value, at, number};
use crate::{bail, tr};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;

// ---------------------------------------------------------------------------
// Anti-xray (valeurs recommandées par la documentation de Paper)
// ---------------------------------------------------------------------------
const OVER_HIDDEN_1: &str = "chest coal_ore deepslate_coal_ore copper_ore deepslate_copper_ore raw_copper_block diamond_ore deepslate_diamond_ore emerald_ore deepslate_emerald_ore gold_ore deepslate_gold_ore iron_ore deepslate_iron_ore raw_iron_block lapis_ore deepslate_lapis_ore redstone_ore deepslate_redstone_ore";
/// Sans « air » : il baisserait les images par seconde des joueurs.
const OVER_HIDDEN_2: &str = "copper_ore deepslate_copper_ore raw_copper_block diamond_ore deepslate_diamond_ore gold_ore deepslate_gold_ore iron_ore deepslate_iron_ore raw_iron_block lapis_ore deepslate_lapis_ore redstone_ore deepslate_redstone_ore";
const OVER_REPL_2: &str = "chest amethyst_block andesite budding_amethyst calcite coal_ore deepslate_coal_ore deepslate diorite dirt emerald_ore deepslate_emerald_ore granite gravel oak_planks smooth_basalt stone tuff";
const NETHER_HIDDEN_1: &str = "ancient_debris nether_gold_ore nether_quartz_ore";
const NETHER_HIDDEN_2: &str = "ancient_debris bone_block glowstone magma_block nether_bricks nether_gold_ore nether_quartz_ore polished_blackstone_bricks";
const NETHER_REPL_2: &str = "basalt blackstone gravel netherrack soul_sand soul_soil";
const XRAY: [&str; 2] = ["anticheat", "anti-xray"];

pub struct Worlds {
    pub overworld: Option<String>,
    pub nether: Option<String>,
}

/// Dossier du monde principal, limité à un nom simple.
pub fn level_name(dir: &Path) -> String {
    let n: String = Properties::read(dir).get("level-name").unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || "_- ".contains(*c)).collect();
    if n.trim().is_empty() { "world".into() } else { n.trim().into() }
}

/// Ancien format (world_nether/) ou nouveau (world/dimensions/minecraft/the_nether/).
pub fn world_configs(dir: &Path) -> Worlds {
    let l = level_name(dir);
    let pick = |c: [String; 2]| c.into_iter().find(|f| dir.join(f).is_file());
    Worlds {
        overworld: pick([format!("{l}/dimensions/minecraft/overworld/paper-world.yml"), format!("{l}/paper-world.yml")]),
        nether: pick([format!("{l}/dimensions/minecraft/the_nether/paper-world.yml"), format!("{l}_nether/paper-world.yml")]),
    }
}

pub fn set_xray(dir: &Path, w: &Worlds, mode: u8) -> Result<Vec<String>> {
    let list = |s: &str| Value::List(s.split_whitespace().map(str::to_owned).collect());
    let mut done = vec![];
    for (file, nether) in [(&w.overworld, false), (&w.nether, true)] {
        let Some(file) = file else { continue };
        let mut v = vec![("enabled", Value::Bool(mode > 0))];
        if mode > 0 {
            let (hidden, repl) = match (nether, mode) {
                (false, 1) => (OVER_HIDDEN_1, ""),
                (false, _) => (OVER_HIDDEN_2, OVER_REPL_2),
                (true, 1) => (NETHER_HIDDEN_1, ""),
                (true, _) => (NETHER_HIDDEN_2, NETHER_REPL_2),
            };
            v.extend([
                ("engine-mode", Value::Int(mode.into())), ("lava-obscures", Value::Bool(false)), ("update-radius", Value::Int(2)), ("use-permission", Value::Bool(false)),
                ("max-block-height", Value::Int(if nether { 128 } else { 64 })), ("hidden-blocks", list(hidden)), ("replacement-blocks", list(repl)),
            ]);
        }
        let paths: Vec<[&str; 3]> = v.iter().map(|(k, _)| [XRAY[0], XRAY[1], *k]).collect();
        let edits: Vec<(&[&str], Value)> = paths.iter().zip(&v).map(|(p, (_, v))| (&p[..], v.clone())).collect();
        yaml::edit(&dir.join(file), &edits)?;
        done.push(format!("{file} : anti-xray {}", if mode == 0 { tr!("désactivé") } else { format!("mode {mode}") }));
    }
    Ok(done)
}

/// Mode réellement écrit. None : fichier absent ou illisible.
pub fn read_xray(dir: &Path, file: Option<&String>) -> Option<u8> {
    let y = yaml::read(&dir.join(file?))?;
    let x = at(&y, &XRAY);
    if x["enabled"].as_bool() != Some(true) { return Some(0); }
    x["engine-mode"].as_i64().filter(|m| (1..=3).contains(m)).map(|m| m as u8)
}

// ---------------------------------------------------------------------------
// GrimAC : alertes seules par défaut
// ---------------------------------------------------------------------------
pub const PUNISHMENTS: &str = "plugins/GrimAC/punishments.yml";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GrimMode {
    Alert,
    Kick,
    Ban,
}

fn keep(c: &str) -> bool {
    let l = c.to_lowercase();
    ["[alert]", "[webhook]", "[log]"].iter().any(|k| l.contains(k))
}

/// Garde les alertes, retire toute sanction, puis ajoute celle choisie au seuil donné.
pub fn set_grim(dir: &Path, mode: GrimMode, threshold: u32) -> Result<Vec<String>> {
    let file = dir.join(PUNISHMENTS);
    if !file.is_file() {
        bail!("Le fichier de sanctions de GrimAC n'existe pas encore."; "Démarre le serveur une fois avec GrimAC installé : il crée sa configuration.");
    }
    if !(5..=1000).contains(&threshold) {
        bail!("Le seuil doit être compris entre 5 et 1000 alertes."; "Choisis un seuil plus élevé pour éviter les sanctions injustes.");
    }
    let why = tr!("Triche détectée");
    let n = yaml::edit_lists(&file, "commands", &|l| {
        let mut l: Vec<String> = l.into_iter().filter(|c| keep(c)).collect();
        match mode {
            GrimMode::Alert => {}
            GrimMode::Kick => l.push(format!("{threshold}:{threshold} kick %player% {why} (%check_name%)")),
            GrimMode::Ban => l.push(format!("{threshold}:0 ban %player% {why} (%check_name%)")),
        }
        l
    })?;
    if n == 0 {
        bail!("Format du fichier de sanctions GrimAC inattendu : rien n'a été modifié."; "Vérifie le fichier dans l'onglet Fichiers.");
    }
    if read_grim(dir) != Some(mode) {
        bail!("La configuration relue de GrimAC ne correspond pas."; "Vérifie plugins/GrimAC/punishments.yml.");
    }
    let what = match mode {
        GrimMode::Alert => tr!("alertes uniquement"),
        GrimMode::Kick => tr!("{0} à partir de {1} alertes", "kick", threshold),
        GrimMode::Ban => tr!("{0} à partir de {1} alertes", "ban", threshold),
    };
    Ok(vec![tr!("{0} : {1} ({2} catégories)", PUNISHMENTS, what, n)])
}

pub fn read_grim(dir: &Path) -> Option<GrimMode> {
    static BAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bban\b").unwrap());
    static KICK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bkick\b").unwrap());
    let y = yaml::read(&dir.join(PUNISHMENTS))?;
    let mut all = vec![];
    collect(&y, &mut all);
    let hit = |r: &Regex| all.iter().any(|c| !keep(c) && r.is_match(c));
    Some(if hit(&BAN) { GrimMode::Ban } else if hit(&KICK) { GrimMode::Kick } else { GrimMode::Alert })
}

fn collect(y: &yaml_rust2::Yaml, out: &mut Vec<String>) {
    if let Some(h) = y.as_hash() {
        for (k, v) in h {
            if k.as_str() == Some("commands") { out.extend(yaml::strings(v).unwrap_or_default()); } else { collect(v, out); }
        }
    }
    y.as_vec().into_iter().flatten().for_each(|v| collect(v, out));
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct GrimAlert {
    #[serde(default)]
    pub at: String,
    pub player: String,
    pub check: String,
}

/// Préfixe de Grim juste après l'en-tête du journal : un joueur ne peut pas imiter une alerte dans le chat.
pub fn parse_alert(line: &str) -> Option<GrimAlert> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:\[[^\]]*\] ?)+:\s*[\[(]?Grim(?:AC)?\b[^A-Za-z0-9_<]*(.*)$").unwrap());
    static BODY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z0-9_]{3,16}) failed ([A-Za-z][A-Za-z0-9 _-]{1,40}?)(?: \(|\s*$| x\d| VL)").unwrap());
    let c = BODY.captures(HEAD.captures(line)?.get(1)?.as_str())?;
    Some(GrimAlert { at: String::new(), player: c[1].into(), check: c[2].trim().into() })
}

/// Paramètres CoreProtect validés : aucun texte libre n'arrive dans la console.
pub fn core_protect(user: &str, time: &str, radius: &str) -> Result<String> {
    let user = user.trim();
    if user.is_empty() {
        bail!("Indique le pseudo du joueur."; "CoreProtect a besoin d'un joueur pour chercher ou annuler des modifications.");
    }
    if !(2..=16).contains(&user.len()) || !user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'#') {
        bail!("Pseudo invalide."; "3 à 16 caractères : lettres, chiffres et « _ ».");
    }
    let digits = |s: &str| (1..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    if !time.is_ascii() || time.is_empty() || !digits(&time[..time.len() - 1]) || !time.ends_with(['s', 'm', 'h', 'd', 'w']) {
        bail!("Durée invalide."; "Exemples : {0}", "30m, 2h, 1d, 1w");
    }
    let r = if radius.trim().is_empty() { "#global" } else { radius.trim() };
    if r != "#global" && !digits(r) {
        bail!("Rayon invalide."; "Un nombre de blocs, ou « #global ».");
    }
    Ok(format!("u:{user} t:{time} r:{r}"))
}

/// Mods qui changent les mouvements ou les combats : faux positifs probables.
pub fn risky(name: &str) -> bool {
    static R: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)combat|epicfight|epic_fight|parcour|parkour|jetpack|elytra|grappl|climb|dash|doublejump|double_jump|wall_?jump|create|mekanism|valkyrien|immersive_portals|gravity|speed|sprint|slide|swim").unwrap());
    R.is_match(name)
}

// ---------------------------------------------------------------------------
// Protections à cocher. None : option absente pour ce type de serveur, ou pas encore créée.
// ---------------------------------------------------------------------------
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Protections {
    /// Minutes avant l'expulsion d'un joueur inactif. 0 = jamais.
    pub afk_minutes: u32,
    pub anti_fly: bool,
    pub secure_chat: bool,
    pub hide_players: bool,
    pub item_obfuscation: Option<bool>,
    pub packet_limiter: Option<bool>,
    pub anti_seed: Option<bool>,
}

const GLOBAL: &str = "config/paper-global.yml";
const WORLD: &str = "config/paper-world-defaults.yml";
const ITEMS: [&str; 4] = ["anticheat", "obfuscation", "items", "enable-item-obfuscation"];
const PACKETS: [&str; 2] = ["packet-limiter", "all-packets"];
const RANDOM: &str = "generate-random-seeds-for-all";

pub fn read_protections(dir: &Path, kind: ServerType) -> Protections {
    let p = Properties::read(dir);
    let is = |k: &str, v: &str| p.get(k).as_deref() == Some(v);
    let mut out = Protections {
        afk_minutes: p.get("player-idle-timeout").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
        anti_fly: !is("allow-flight", "true"),
        secure_chat: !is("enforce-secure-profile", "false"),
        hide_players: is("hide-online-players", "true"),
        ..Default::default()
    };
    if kind.plugins() {
        if let Some(g) = yaml::read(&dir.join(GLOBAL)) {
            out.item_obfuscation = Some(at(&g, &ITEMS).as_bool() == Some(true));
            out.packet_limiter = Some(number(&at(&g, &PACKETS)["max-packet-rate"]).is_some_and(|r| r > 0.0));
        }
        // Décorations ET structures : les deux doivent être aléatoires.
        out.anti_seed = yaml::read(&dir.join(WORLD)).map(|w| ["feature-seeds", "structure-seeds"].iter().all(|k| w[*k][RANDOM].as_bool() == Some(true)));
    }
    out
}

pub fn write_protections(dir: &Path, kind: ServerType, want: &Protections) -> Result<Vec<String>> {
    if want.afk_minutes > 1440 {
        bail!("Délai anti-AFK invalide."; "Choisis entre 1 et 1440 minutes.");
    }
    let state = |on: bool| if on { tr!("activé") } else { tr!("désactivé") };
    props::apply(dir, &[
        ("player-idle-timeout", want.afk_minutes.to_string()),
        ("allow-flight", (!want.anti_fly).to_string()),
        ("enforce-secure-profile", want.secure_chat.to_string()),
        ("hide-online-players", want.hide_players.to_string()),
    ])?;
    let afk = if want.afk_minutes > 0 { format!("{} min", want.afk_minutes) } else { tr!("désactivé") };
    let mut done = vec![tr!("server.properties : anti-AFK {0}, anti-vol {1}, chat signé {2}, liste des joueurs {3}", afk, state(want.anti_fly), state(want.secure_chat), if want.hide_players { tr!("masquée") } else { tr!("visible") })];
    if kind == ServerType::Purpur && dir.join("purpur.yml").is_file() {
        // Purpur marque seulement le joueur « AFK » si kick-if-idle est faux.
        yaml::edit(&dir.join("purpur.yml"), &[(&["world-settings", "default", "gameplay-mechanics", "player", "idle-timeout", "kick-if-idle"], Value::Bool(want.afk_minutes > 0))])?;
    }
    let paper = [want.item_obfuscation, want.packet_limiter, want.anti_seed];
    if !kind.plugins() || paper.iter().all(Option::is_none) {
        return Ok(done);
    }
    if !dir.join(GLOBAL).is_file() || !dir.join(WORLD).is_file() {
        done.push(tr!("Options Paper non appliquées : démarre le serveur une première fois pour créer ses fichiers de configuration."));
        return Ok(done);
    }
    let mut g: Vec<(Vec<&str>, Value)> = vec![];
    if let Some(on) = want.item_obfuscation { g.push((ITEMS.to_vec(), Value::Bool(on))); }
    if let Some(on) = want.packet_limiter {
        // Valeurs par défaut de Paper. -1 = limiteur coupé.
        for (k, v) in [("action", Value::Str("KICK".into())), ("interval", Value::Real(7.0)), ("max-packet-rate", Value::Real(if on { 500.0 } else { -1.0 }))] {
            g.push((vec![PACKETS[0], PACKETS[1], k], v));
        }
    }
    yaml::edit(&dir.join(GLOBAL), &g.iter().map(|(p, v)| (&p[..], v.clone())).collect::<Vec<_>>())?;
    if let Some(on) = want.anti_seed {
        yaml::edit(&dir.join(WORLD), &[(&["feature-seeds", RANDOM], Value::Bool(on)), (&["structure-seeds", RANDOM], Value::Bool(on))])?;
    }
    let s = |v: Option<bool>| state(v == Some(true));
    done.push(tr!("configs Paper : masquage des objets {0}, limiteur de paquets {1}, anti-seed-cracking {2}", s(want.item_obfuscation), s(want.packet_limiter), s(want.anti_seed)));
    if read_protections(dir, kind) != *want {
        bail!("La configuration relue ne correspond pas à ce qui a été écrit."; "Vérifie server.properties et config/ dans l'onglet Fichiers.");
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alertes_non_imitables() {
        let a = parse_alert("[12:00:00 INFO]: Grim » Sam_1 failed Simulation (x12) /gl .001").unwrap();
        assert_eq!((a.player.as_str(), a.check.as_str()), ("Sam_1", "Simulation"));
        for fake in ["[12:00:00 INFO]: <Bob> Grim » Sam failed Fly (x1)", "[12:00:00 INFO]: <Grim> Sam failed Fly", "Grim » Sam failed Fly", "[a]: [Not Secure] <x> [b]: Grim Sam failed Fly"] {
            assert_eq!(parse_alert(fake), None, "{fake}");
        }
    }

    #[test]
    fn commande_coreprotect_fermee() {
        assert_eq!(core_protect("Sam", "2h", "").unwrap(), "u:Sam t:2h r:#global");
        for (u, t, r) in [("", "2h", ""), ("Sam r:#global", "2h", ""), ("Sam", "2h t:1w", ""), ("Sam", "é", ""), ("Sam", "h", ""), ("Sam", "2h", "10 u:Bob"), ("Sam\nop x", "2h", "")] {
            assert!(core_protect(u, t, r).is_err());
        }
    }

    #[test]
    fn protections_relues() {
        let d = std::env::temp_dir().join(format!("lc-ac-{}", crate::fs_safe::random_hex(4)));
        let put = |f: &str, c: &str| crate::fs_safe::write_atomic(&d.join(f), c.as_bytes()).unwrap();
        put("server.properties", "allow-flight=true\nlevel-name=world\n");
        put(GLOBAL, "# Paper\nanticheat:\n  obfuscation:\n    items:\n      enable-item-obfuscation: false\npacket-limiter:\n  all-packets:\n    action: KICK\n    interval: 7.0\n    max-packet-rate: 500.0\n");
        put(WORLD, "feature-seeds:\n  generate-random-seeds-for-all: false\n");
        let want = Protections { afk_minutes: 20, anti_fly: true, secure_chat: true, hide_players: true, item_obfuscation: Some(true), packet_limiter: Some(false), anti_seed: Some(true) };
        write_protections(&d, ServerType::Paper, &want).unwrap();
        assert_eq!(read_protections(&d, ServerType::Paper), want);
        put("world/paper-world.yml", "_version: 31\n");
        put("world_nether/paper-world.yml", "_version: 31\nanticheat:\n  anti-xray:\n    enabled: true\n    engine-mode: 1\n");
        for m in [2, 1, 0] {
            let w = world_configs(&d);
            assert_eq!(set_xray(&d, &w, m).unwrap().len(), 2);
            assert_eq!((read_xray(&d, w.overworld.as_ref()), read_xray(&d, w.nether.as_ref())), (Some(m), Some(m)));
        }
        put(PUNISHMENTS, "Punishments:\n  A:\n    commands:\n      - \"100:40 [alert]\"\n      - \"100:0 ban %player%\"\n");
        assert_eq!(read_grim(&d), Some(GrimMode::Ban));
        for m in [GrimMode::Kick, GrimMode::Ban, GrimMode::Alert] {
            set_grim(&d, m, 50).unwrap();
            assert_eq!(read_grim(&d), Some(m));
        }
        crate::fs_safe::remove_dir(&d).unwrap();
    }
}
