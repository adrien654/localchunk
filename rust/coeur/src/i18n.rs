//! Traductions. Le français du code sert de clé ; une langue n'est lue qu'au moment où elle est choisie.
//! Chaque application donne ses propres fichiers au démarrage (`init`).
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

pub const LANGS: &[(&str, &str)] = &[
    ("fr", "Français"), ("en", "English"), ("es", "Español"), ("de", "Deutsch"), ("it", "Italiano"), ("pl", "Polski"), ("ru", "Русский"),
    ("tr", "Türkçe"), ("zh", "中文（简体）"), ("ja", "日本語"), ("ko", "한국어"), ("hi", "हिन्दी"), ("ar", "العربية"),
];
const N: usize = 13;

static FILES: OnceLock<[&'static str; N]> = OnceLock::new();
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static LOADED: [OnceLock<HashMap<String, Arc<str>>>; N] = [const { OnceLock::new() }; N];

/// Fichiers JSON des langues, dans l'ordre de `LANGS`.
pub fn init(files: [&'static str; N]) {
    let _ = FILES.set(files);
}

/// « zh-CN », « es-419 »… ; anglais si la langue n'est pas proposée.
pub fn set(code: &str) -> &'static str {
    let base = code.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    let i = LANGS.iter().position(|(c, _)| *c == base).unwrap_or(1);
    CURRENT.store(i, Relaxed);
    LANGS[i].0
}

pub fn current() -> (&'static str, &'static str) {
    LANGS[CURRENT.load(Relaxed)]
}

pub fn rtl() -> bool {
    current().0 == "ar"
}

pub fn t(key: &str) -> Arc<str> {
    let i = CURRENT.load(Relaxed);
    let d = LOADED[i].get_or_init(|| FILES.get().and_then(|f| serde_json::from_str(f[i]).ok()).unwrap_or_default());
    d.get(key).cloned().unwrap_or_else(|| key.into())
}

/// Texte avec {0}, {1}… Lu en une passe : un argument contenant « {1} » n'est jamais réinterprété.
pub fn tf(key: &str, args: &[&str]) -> String {
    let model = t(key);
    let mut out = String::with_capacity(model.len() + 32);
    let mut rest = &*model;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // « {{ » et « }} » : accolades voulues.
        if rest.starts_with("{{") || rest.starts_with("}}") {
            out.push_str(&rest[..1]);
            rest = &rest[2..];
            continue;
        }
        let n = rest.find('}').filter(|_| rest.starts_with('{')).and_then(|e| Some((rest[1..e].parse::<usize>().ok()?, e)));
        let (text, skip) = n.map_or((&rest[..1], 1), |(n, e)| (args.get(n).copied().unwrap_or(""), e + 1));
        out.push_str(text);
        rest = &rest[skip..];
    }
    out.push_str(rest);
    out
}
