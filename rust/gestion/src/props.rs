//! server.properties, avec les vraies règles de Java (suites de lignes, échappements, clés en double), en gardant
//! l'ordre et les commentaires.
use crate::model::NetworkMode;
use crate::text::{Error, Result};
use crate::{bail, err, fs_safe, tr};
use std::path::Path;

pub struct Properties {
    lines: Vec<String>,
}

const BLANK: [char; 3] = [' ', '\t', '\u{c}'];

fn comment(l: &str) -> bool {
    l.trim_start_matches(BLANK).starts_with(['#', '!'])
}

/// Un nombre impair de « \ » en fin de ligne : la valeur continue sur la ligne suivante.
fn continues(l: &str) -> bool {
    !comment(l) && l.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
}

struct Group {
    start: usize,
    end: usize,
    text: String,
}

impl Properties {
    pub fn parse(text: &str) -> Self {
        Self { lines: text.replace("\r\n", "\n").replace('\r', "\n").split('\n').map(str::to_owned).collect() }
    }

    pub fn read(dir: &Path) -> Self {
        Self::parse(&std::fs::read(dir.join("server.properties")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default())
    }

    fn groups(&self) -> Vec<Group> {
        let mut out = vec![];
        let mut i = 0;
        while i < self.lines.len() {
            let start = i;
            let mut text = self.lines[i].clone();
            i += 1;
            while continues(&text) {
                text.pop();
                match self.lines.get(i) {
                    Some(n) => text.push_str(n.trim_start_matches(BLANK)),
                    None => break,
                }
                i += 1;
            }
            out.push(Group { start, end: i, text });
        }
        out
    }

    /// Comme Java : la dernière définition gagne.
    pub fn get(&self, key: &str) -> Option<String> {
        self.groups().iter().filter_map(|g| pair(&g.text)).filter(|(k, _)| k == key).map(|(_, v)| v).next_back()
    }

    /// Première définition remplacée sur place, les autres retirées.
    pub fn set(&mut self, key: &str, value: &str) {
        let line = format!("{}={}", encode(key, true), encode(value, false));
        let mut kept: Vec<String> = vec![];
        let mut placed = false;
        for g in self.groups() {
            if pair(&g.text).is_none_or(|(k, _)| k != key) {
                kept.extend_from_slice(&self.lines[g.start..g.end]);
            } else if !placed {
                kept.push(line.clone());
                placed = true;
            }
        }
        if !placed {
            while kept.last().is_some_and(String::is_empty) {
                kept.pop();
            }
            // Dernière ligne ouverte par « \ » : une ligne vide la ferme, sinon la clé serait avalée.
            if kept.last().is_some_and(|l| continues(l)) {
                kept.push(String::new());
            }
            kept.push(line);
        }
        self.lines = kept;
    }

    /// Ligne que Java refuserait (« \u » mal formé) : il abandonnerait TOUT le fichier.
    fn malformed(&self) -> Option<String> {
        self.groups().into_iter().map(|g| g.text).find(|t| {
            let c: Vec<char> = t.chars().collect();
            let mut i = 0;
            while !comment(t) && i < c.len() {
                if c[i] == '\\' {
                    i += 1;
                    if c.get(i) == Some(&'u') && !(1..=4).all(|n| c.get(i + n).is_some_and(char::is_ascii_hexdigit)) {
                        return true;
                    }
                }
                i += 1;
            }
            false
        })
    }
}

impl std::fmt::Display for Properties {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.lines.join("\n");
        write!(f, "{s}{}", if s.ends_with('\n') { "" } else { "\n" })
    }
}

fn pair(line: &str) -> Option<(String, String)> {
    let t = line.trim_start_matches(BLANK);
    if t.is_empty() || comment(t) {
        return None;
    }
    let mut skip = false;
    let i = t
        .char_indices()
        .find(|(_, c)| {
            if std::mem::take(&mut skip) {
                return false;
            }
            skip = *c == '\\';
            "=: \t\u{c}".contains(*c)
        })
        .map_or(t.len(), |(i, _)| i);
    let rest = t[i..].trim_start_matches(BLANK);
    let rest = rest.strip_prefix(['=', ':']).unwrap_or(rest).trim_start_matches(BLANK);
    Some((decode(&t[..i]), decode(rest)))
}

fn decode(s: &str) -> String {
    let mut units: Vec<u16> = vec![];
    let mut c = s.chars();
    let push = |ch: char, units: &mut Vec<u16>| units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
    while let Some(ch) = c.next() {
        if ch != '\\' {
            push(ch, &mut units);
            continue;
        }
        match c.next() {
            Some('u') => {
                let hex: String = c.clone().take(4).collect();
                match (hex.len() == 4).then(|| u16::from_str_radix(&hex, 16).ok()).flatten() {
                    Some(u) => {
                        units.push(u);
                        c.nth(3);
                    }
                    None => units.extend("\\u".encode_utf16()),
                }
            }
            Some(e) => push(match e { 't' => '\t', 'r' => '\r', 'n' => '\n', 'f' => '\u{c}', e => e }, &mut units),
            None => {}
        }
    }
    String::from_utf16_lossy(&units)
}

fn encode(s: &str, key: bool) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        match ch {
            '\t' => out.push_str("\\t"),
            '\u{c}' => out.push_str("\\f"),
            _ if ch == '\\' || (key && " =:#!".contains(ch)) || (i == 0 && ch == ' ') => out.extend(['\\', ch]),
            ' '..='~' => out.push(ch),
            _ => ch.encode_utf16(&mut [0; 2]).iter().for_each(|u| out.push_str(&format!("\\u{u:04x}"))),
        }
    }
    out
}

/// Réglages de sécurité imposés à CHAQUE démarrage. Seul le Wi-Fi local écoute au-delà de ce PC.
pub fn secure_defaults(port: u16, network: NetworkMode) -> Vec<(&'static str, String)> {
    let ip = if network == NetworkMode::Lan { "" } else { "127.0.0.1" };
    vec![
        ("server-port", port.to_string()),
        ("server-ip", ip.into()),
        ("enable-rcon", "false".into()),
        ("enable-query", "false".into()),
        ("management-server-enabled", "false".into()),
        ("online-mode", "true".into()),
        ("enable-command-block", "false".into()),
    ]
}

/// Réglages posés à la création seulement : l'utilisateur peut les changer ensuite.
pub fn creation_defaults(motd: &str) -> Vec<(&'static str, String)> {
    let motd = motd.replace(['\r', '\n', '\\'], " ").chars().take(59).collect();
    vec![("white-list", "true".into()), ("enforce-whitelist", "true".into()), ("motd", motd), ("op-permission-level", "4".into()), ("spawn-protection", "16".into())]
}

pub fn apply(dir: &Path, values: &[(&str, String)]) -> Result<()> {
    let file = dir.join("server.properties");
    let text = match std::fs::read(&file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "#Minecraft server properties\n".into(),
        Err(e) => return Err(e.into()),
    };
    let mut p = Properties::parse(&text);
    for (k, v) in values {
        if v.contains(['\r', '\n', '\0']) || k.contains(['\r', '\n', '=', ':']) {
            return Err(Error::technical(tr!("valeur de propriété invalide")));
        }
        p.set(k, v);
    }
    if let Some(bad) = p.malformed() {
        bail!("Le fichier server.properties est mal écrit : Minecraft ne pourrait pas le lire."; "Corrige cette ligne dans l'onglet Fichiers : {0}", bad.chars().take(80).collect::<String>());
    }
    // Relu comme Java le lira : chaque réglage de sécurité doit avoir exactement la valeur voulue.
    let out = p.to_string();
    let check = Properties::parse(&out);
    for (k, v) in values {
        if check.get(k).as_deref() != Some(v) {
            return Err(err!("Impossible de garantir la propriété de sécurité : {0}", k; "Réessaie."));
        }
    }
    fs_safe::write_atomic(&file, out.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regles_de_java() {
        let p = Properties::parse("#a=1\n  motd = Bonjour \\\n     toi\nonline-mode:true\nonline-mode=false\nclé\\ x=\\u00e9\\t.\n!b=2\nvide\npath=C\\:\\\\a\n");
        assert_eq!(p.get("motd").as_deref(), Some("Bonjour toi"));
        assert_eq!(p.get("online-mode").as_deref(), Some("false"));
        assert_eq!(p.get("clé x").as_deref(), Some("é\t."));
        assert_eq!((p.get("vide").as_deref(), p.get("path").as_deref(), p.get("a"), p.get("b")), (Some(""), Some("C:\\a"), None, None));
    }

    #[test]
    fn reglage_piege_ecrase() {
        // Suite de ligne, espace, deux-points, doublon, clé échappée : rien ne contourne le réglage imposé.
        for trap in ["online-mode=false\n", "online-mode : false\nonline-mode=false", "motd=x\\\nonline-mode=false\n", "online\\-mode=false\n", "\\u006fnline-mode=false", "x=1\\", "\u{c}online-mode false"] {
            let mut p = Properties::parse(trap);
            p.set("online-mode", "true");
            assert_eq!(Properties::parse(&p.to_string()).get("online-mode").as_deref(), Some("true"), "{trap:?}");
        }
    }

    #[test]
    fn valeurs_conservees() {
        for v in ["§6Été ✨ 日本", " espace", "a\\b", "=:#!", "\\u00zz", "😀"] {
            let mut p = Properties::parse("# garde\nautre=1");
            p.set("motd", v);
            let s = p.to_string();
            assert!(s.starts_with("# garde\nautre=1\n") && s.is_ascii());
            assert_eq!(Properties::parse(&s).get("motd").as_deref(), Some(v));
        }
        assert!(Properties::parse("a=\\u12").malformed().is_some() && Properties::parse("a=\\\\u12\n#\\u").malformed().is_none());
    }
}
