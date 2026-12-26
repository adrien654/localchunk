//! Messages Discord d'un serveur (webhook). Adresses officielles seulement, aucune mention possible, jeton jamais
//! montré ni écrit dans un journal.
use crate::text::Result;
use crate::{bail, err};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::mpsc;

static WEBHOOK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^https://(?:(?:ptb|canary)\.)?(?:discord\.com|discordapp\.com)/api/webhooks/(\d{17,20})/([A-Za-z0-9_-]{60,100})$").unwrap());
const AVATAR: &str = "https://localchunk.com/apple-touch-icon.png";
/// Discord accepte 30 messages par minute et par webhook.
const GAP: Duration = Duration::from_millis(2100);

pub fn check(url: &str) -> Result<String> {
    let u = url.trim();
    if WEBHOOK.is_match(u) {
        return Ok(u.into());
    }
    bail!("Adresse de webhook Discord invalide."; "Dans Discord : Paramètres du salon › Intégrations › Webhooks › Nouveau webhook › Copier l'URL du webhook.")
}

/// Identifiant seulement, jamais le jeton.
pub fn mask(url: &str) -> String {
    WEBHOOK.captures(url).map_or(String::new(), |c| format!("https://discord.com/api/webhooks/{}/••••••", &c[1]))
}

/// Neutralise la mise en forme Discord dans un nom choisi par quelqu'un.
pub fn escape(s: &str) -> String {
    s.chars().take(100).flat_map(|c| "\\*_`~|>#[]()-".contains(c).then_some('\\').into_iter().chain([c])).collect()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().user_agent("LocalChunk").https_only(true).redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(15)).build().expect("client HTTPS")
}

fn body(extra: Value) -> Value {
    let mut b = json!({ "username": "LocalChunk", "avatar_url": AVATAR, "allowed_mentions": { "parse": [] } });
    b.as_object_mut().expect("objet").extend(extra.as_object().expect("objet").clone());
    b
}

#[derive(Clone)]
pub struct Notifier(mpsc::Sender<(String, Value)>);

impl Notifier {
    pub fn new() -> Self {
        // File courte : les messages en trop sont abandonnés plutôt que d'arriver une heure plus tard.
        let (tx, mut rx) = mpsc::channel::<(String, Value)>(20);
        tokio::spawn(async move {
            let c = client();
            while let Some((url, b)) = rx.recv().await {
                let limited = c.post(url).json(&b).send().await.is_ok_and(|r| r.status().as_u16() == 429);
                tokio::time::sleep(if limited { Duration::from_secs(10) } else { GAP }).await;
            }
        });
        Self(tx)
    }

    pub fn post(&self, url: &str, text: &str, color: u32, footer: &str) {
        if WEBHOOK.is_match(url) {
            let cut = |s: &str, n| s.chars().take(n).collect::<String>();
            let e = json!({ "embeds": [{ "description": cut(text, 2000), "color": color, "footer": { "text": cut(footer, 200) }, "timestamp": crate::model::now_iso() }] });
            let _ = self.0.try_send((url.into(), body(e)));
        }
    }
}

impl Default for Notifier {
    fn default() -> Self {
        Self::new()
    }
}

/// Bouton « Tester » : réponse claire si Discord refuse.
pub async fn test(url: &str, text: &str) -> Result<()> {
    let r = client().post(check(url)?).json(&body(json!({ "content": text }))).send().await;
    let s = r.map_err(|_| err!("Discord est injoignable."; "Vérifie ta connexion Internet puis réessaie."))?.status();
    match s.as_u16() {
        401 | 404 => bail!("Ce webhook n'existe plus."; "Il a peut-être été supprimé dans Discord : crée-en un nouveau et colle sa nouvelle URL."),
        200..=299 => Ok(()),
        n => bail!("Discord a refusé le message ({0}).", n; "Réessaie dans une minute."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhooks() {
        let ok = format!("https://discord.com/api/webhooks/{}/{}", "1".repeat(18), "a".repeat(68));
        assert!(check(&format!(" {ok} ")).is_ok() && !mask(&ok).contains("aaa") && mask(&ok).contains("111"));
        for bad in [ok.replace("https", "http"), ok.replace("discord.com", "discord.com.evil.io"), ok.replace("discord.com", "evil.com/discord.com"), format!("{ok}?x=1"), format!("{ok}\n"), ok.replace("/api", "/x/api")] {
            assert!(bad.trim() == ok || check(&bad).is_err(), "{bad}");
        }
        assert_eq!(escape("**@x** [a](b)"), "\\*\\*@x\\*\\* \\[a\\]\\(b\\)");
    }
}
