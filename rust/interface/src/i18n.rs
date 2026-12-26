//! Textes traduits, au format de l'interface.
use gpui::SharedString;
pub use lc_coeur::i18n::{LANGS, current, rtl, set};

pub fn t(key: &str) -> SharedString {
    lc_coeur::i18n::t(key).into()
}

pub fn tf(key: &str, args: &[&str]) -> SharedString {
    lc_coeur::i18n::tf(key, args).into()
}

fn local(secs: i64) -> Option<chrono::DateTime<chrono::Local>> {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(secs, 0).single()
}

/// Date courte dans l'ordre habituel de la langue.
fn short(d: &chrono::DateTime<chrono::Local>) -> String {
    use chrono::Datelike;
    let (y, m, j) = (d.year(), d.month(), d.day());
    match current().0 {
        "en" => format!("{m}/{j}/{y}"),
        "de" | "pl" | "ru" | "tr" => format!("{j:02}.{m:02}.{y}"),
        "zh" | "ja" => format!("{y}/{m}/{j}"),
        "ko" => format!("{y}. {m}. {j}."),
        "hi" | "ar" | "es" | "it" => format!("{j}/{m}/{y}"),
        _ => format!("{j:02}/{m:02}/{y}"),
    }
}

pub fn date(secs: u64) -> String {
    i64::try_from(secs).ok().and_then(local).map(|d| short(&d)).unwrap_or_default()
}

/// « 2026-12-25T21:04:05Z » → date et heure locales.
pub fn date_time(iso: &str) -> String {
    let d = chrono::DateTime::parse_from_rfc3339(iso).ok().and_then(|d| local(d.timestamp()));
    d.map(|d| format!("{} {}", short(&d), d.format("%H:%M"))).unwrap_or_default()
}

pub fn days_since(iso: &str) -> Option<i64> {
    Some((chrono::Utc::now() - chrono::DateTime::parse_from_rfc3339(iso).ok()?.to_utc()).num_days())
}
