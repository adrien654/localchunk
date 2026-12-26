//! Fichiers YAML de Paper, Purpur, GrimAC et Youer : une valeur changée à la fois, commentaires et ordre gardés.
//! Après chaque écriture, le résultat est relu par un vrai analyseur : la valeur doit être exactement celle voulue.
use crate::text::Result;
use crate::{bail, err, fs_safe};
use std::path::Path;
use yaml_rust2::{Yaml, YamlLoader};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(String),
    List(Vec<String>),
}

pub struct Doc {
    lines: Vec<String>,
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

impl Value {
    fn lines(&self, key: &str, pad: usize) -> Vec<String> {
        let p = " ".repeat(pad);
        let one = |v: String| vec![format!("{p}{key}: {v}")];
        match self {
            Self::Bool(b) => one(b.to_string()),
            Self::Int(i) => one(i.to_string()),
            Self::Real(f) => one(format!("{f:?}")),
            Self::Str(s) => one(quoted(s)),
            Self::List(l) if l.is_empty() => one("[]".into()),
            Self::List(l) => std::iter::once(format!("{p}{key}:")).chain(l.iter().map(|x| format!("{p}- {}", quoted(x)))).collect(),
        }
    }

    fn is(&self, y: &Yaml) -> bool {
        match (self, y) {
            (Self::Bool(a), Yaml::Boolean(b)) => a == b,
            (Self::Int(a), Yaml::Integer(b)) => a == b,
            (Self::Real(a), y) => number(y).is_some_and(|b| *a == b),
            (Self::Str(a), Yaml::String(b)) => a == b,
            (Self::List(a), Yaml::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| b.as_str() == Some(a)),
            _ => false,
        }
    }
}

pub fn number(y: &Yaml) -> Option<f64> {
    y.as_i64().map(|i| i as f64).or_else(|| y.as_f64())
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start_matches(' ').len()
}
fn blank(l: &str) -> bool {
    let t = l.trim_start();
    t.is_empty() || t.starts_with('#')
}
fn key_of(l: &str) -> Option<&str> {
    let t = l.trim_start();
    let (k, rest) = match t.chars().next()? {
        q @ ('"' | '\'') => t[1..].split_once(q).map(|(k, r)| (k, r.trim_start()))?,
        '-' if t[1..].starts_with(' ') || t.len() == 1 => return None,
        _ => t.find(": ").or_else(|| t.trim_end().ends_with(':').then(|| t.trim_end().len() - 1)).map(|i| (&t[..i], &t[i..]))?,
    };
    rest.starts_with(':').then_some(k)
}

impl Doc {
    pub fn parse(text: &str) -> Self {
        Self { lines: text.replace("\r\n", "\n").trim_end_matches('\n').split('\n').map(str::to_owned).collect() }
    }

    fn text(&self) -> String {
        self.lines.join("\n") + "\n"
    }

    /// Fin du bloc de la clé en `at` : première ligne utile qui n'en fait plus partie.
    fn end(&self, at: usize, pad: usize) -> usize {
        let more = |l: &String| blank(l) || indent(l) > pad || (indent(l) == pad && l.trim_start().starts_with('-') && key_of(l).is_none());
        let mut e = at + 1 + self.lines[at + 1..].iter().take_while(|l| more(l)).count();
        // Les commentaires qui suivent appartiennent à la clé d'après.
        while e > at + 1 && blank(&self.lines[e - 1]) {
            e -= 1;
        }
        e
    }

    fn child(&self, from: usize, to: usize, key: &str) -> (usize, Option<usize>) {
        let pad = self.lines[from..to].iter().find(|l| !blank(l) && *l != "---").map_or(0, |l| indent(l));
        (pad, (from..to).find(|i| !blank(&self.lines[*i]) && indent(&self.lines[*i]) == pad && key_of(&self.lines[*i]) == Some(key)))
    }

    pub fn set(&mut self, path: &[&str], v: &Value) {
        let (mut from, mut to, mut parent) = (0, self.lines.len(), None::<usize>);
        for (n, key) in path.iter().enumerate() {
            let last = n + 1 == path.len();
            let empty = self.lines[from..to].iter().all(|l| blank(l) || l == "---");
            let (pad, found) = self.child(from, to, key);
            let pad = if empty { parent.map_or(0, |p| p + 2) } else { pad };
            match found {
                Some(i) if last => {
                    let e = self.end(i, pad);
                    self.lines.splice(i..e, v.lines(key, pad));
                }
                Some(i) => {
                    let e = self.end(i, pad);
                    // « clé: {} » ou « clé: null » : devient un vrai bloc.
                    if e == i + 1 { self.lines[i] = format!("{}{key}:", " ".repeat(pad)); }
                    (from, to, parent) = (i + 1, e, Some(pad));
                }
                None => {
                    // Absente : ajoutée avec toute sa descendance, à la fin du bloc.
                    let mut add: Vec<String> = path[n..path.len() - 1].iter().enumerate().map(|(d, k)| format!("{}{k}:", " ".repeat(pad + 2 * d))).collect();
                    add.extend(v.lines(path[path.len() - 1], pad + 2 * (path.len() - 1 - n)));
                    self.lines.splice(to..to, add);
                    return;
                }
            }
        }
    }

    /// Réécrit toutes les listes nommées `name`, où qu'elles soient. Renvoie leur nombre.
    pub fn rewrite_lists(&mut self, name: &str, f: &dyn Fn(Vec<String>) -> Vec<String>) -> usize {
        let (mut i, mut n) = (0, 0);
        while i < self.lines.len() {
            let l = &self.lines[i];
            if !blank(l) && key_of(l) == Some(name) && l.trim_end().ends_with(':') {
                let pad = indent(l);
                let e = self.end(i, pad);
                let block: String = self.lines[i..e].iter().map(|l| format!("{}\n", &l.get(pad..).unwrap_or(""))).collect();
                if let Some(old) = load(&block).and_then(|y| strings(&y[name])) {
                    let new = Value::List(f(old)).lines(name, pad);
                    self.lines.splice(i..e, new.clone());
                    i += new.len();
                    n += 1;
                    continue;
                }
            }
            i += 1;
        }
        n
    }
}

pub fn strings(y: &Yaml) -> Option<Vec<String>> {
    y.as_vec()?.iter().map(|x| x.as_str().map(str::to_owned)).collect()
}

fn load(text: &str) -> Option<Yaml> {
    let mut d = YamlLoader::load_from_str(text).ok()?;
    if d.is_empty() { None } else { Some(d.swap_remove(0)) }
}

/// None : absent ou illisible.
pub fn read(file: &Path) -> Option<Yaml> {
    (std::fs::metadata(file).ok()?.len() < 8 << 20).then_some(())?;
    load(&std::fs::read_to_string(file).ok()?)
}

pub fn at<'a>(y: &'a Yaml, path: &[&str]) -> &'a Yaml {
    path.iter().fold(y, |y, k| &y[*k])
}

fn invalid(file: &Path) -> crate::text::Error {
    err!("Le fichier {0} n'est pas un YAML valide.", file.file_name().unwrap_or_default().to_string_lossy(); "Corrige-le dans l'onglet Fichiers ou restaure un backup.")
}

pub fn edit(file: &Path, values: &[(&[&str], Value)]) -> Result<()> {
    let text = std::fs::read_to_string(file)?;
    load(&text).ok_or_else(|| invalid(file))?;
    let mut d = Doc::parse(&text);
    for (p, v) in values {
        d.set(p, v);
    }
    let out = d.text();
    let y = load(&out).ok_or_else(|| invalid(file))?;
    if !values.iter().all(|(p, v)| v.is(at(&y, p))) {
        bail!("La configuration relue ne correspond pas à ce qui a été écrit."; "Vérifie le fichier dans l'onglet Fichiers.");
    }
    fs_safe::write_atomic(file, out.as_bytes())
}

pub fn edit_lists(file: &Path, name: &str, f: &dyn Fn(Vec<String>) -> Vec<String>) -> Result<usize> {
    let text = std::fs::read_to_string(file)?;
    load(&text).ok_or_else(|| invalid(file))?;
    let mut d = Doc::parse(&text);
    let n = d.rewrite_lists(name, f);
    let out = d.text();
    load(&out).ok_or_else(|| invalid(file))?;
    if n > 0 {
        fs_safe::write_atomic(file, out.as_bytes())?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(text: &str, path: &[&str], v: Value) -> String {
        let mut d = Doc::parse(text);
        d.set(path, &v);
        let out = d.text();
        assert!(v.is(at(&load(&out).unwrap(), path)), "{out}");
        out
    }

    #[test]
    fn remplace_en_gardant_le_reste() {
        let t = "# tête\nanticheat:\n  anti-xray:\n    enabled: false # non\n    hidden-blocks:\n    - a\n    - b\n    # note\n    max: 64\n  autre: 1\nfin: x\n";
        assert_eq!(set(t, &["anticheat", "anti-xray", "enabled"], Value::Bool(true)), t.replace("enabled: false # non", "enabled: true"));
        assert_eq!(set(t, &["anticheat", "anti-xray", "hidden-blocks"], Value::List(vec!["é'".into()])), t.replace("    - a\n    - b\n", "    - 'é'''\n"));
        assert_eq!(set(t, &["anticheat", "anti-xray", "hidden-blocks"], Value::List(vec![])), t.replace("hidden-blocks:\n    - a\n    - b\n", "hidden-blocks: []\n"));
        assert_eq!(set(t, &["fin"], Value::Int(3)), t.replace("fin: x", "fin: 3"));
    }

    #[test]
    fn ajoute_ce_qui_manque() {
        assert!(set("a: 1\n", &["x", "y", "z"], Value::Real(-1.0)).starts_with("a: 1\nx:\n  y:\n    z: -1.0"));
        set("a:\n  b: 1\nc: 2\n", &["a", "n"], Value::Bool(true));
        set("a: {}\nc: 2\n", &["a", "n", "m"], Value::Str("oui: # non".into()));
        set("\"a\":\n  'b c': 1\n", &["a", "b c"], Value::Int(2));
        set("# rien\n", &["a"], Value::Int(2));
    }

    #[test]
    fn listes_de_sanctions() {
        let t = "Punishments:\n  Simulation:\n    checks:\n      - \"Simulation\"\n    commands:\n      - \"100:40 [alert]\"\n      - \"100:0 ban %player%\"\n  Autre:\n    commands:\n    - '1:1 kick'\n    x: 1\n";
        let mut d = Doc::parse(t);
        assert_eq!(d.rewrite_lists("commands", &|l| l.into_iter().filter(|c| c.contains("[alert]")).collect()), 2);
        let y = load(&d.text()).unwrap();
        assert_eq!(strings(&y["Punishments"]["Simulation"]["commands"]).unwrap(), ["100:40 [alert]"]);
        assert_eq!(strings(&y["Punishments"]["Simulation"]["checks"]).unwrap(), ["Simulation"]);
        assert!(strings(&y["Punishments"]["Autre"]["commands"]).unwrap().is_empty() && y["Punishments"]["Autre"]["x"].as_i64() == Some(1));
    }
}
