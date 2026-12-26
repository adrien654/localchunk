//! Téléchargements : HTTPS, liste fermée de sources officielles, empreinte obligatoire.
use crate::text::{Error, Result};
use crate::{bail, err, fs_safe, tr};
use futures_util::StreamExt;
use reqwest::{Client, Response, redirect};
use serde::de::DeserializeOwned;
use sha2::Digest;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use url::Url;

const HOSTS: &[&str] = &[
    "piston-meta.mojang.com", "piston-data.mojang.com", "launchermeta.mojang.com", "launcher.mojang.com",
    "fill.papermc.io", "fill-data.papermc.io", "api.purpurmc.org", "meta.fabricmc.net", "maven.fabricmc.net",
    "files.minecraftforge.net", "maven.minecraftforge.net", "maven.neoforged.net",
    // Java (Eclipse Adoptium) : les fichiers sont hébergés sur GitHub.
    "api.adoptium.net", "github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com",
    "api.playit.gg", "api.modrinth.com", "cdn.modrinth.com", "api.github.com", "api.mohistmc.com", "mohistmc.com",
];
const USER_AGENT: &str = concat!("LocalChunk/", env!("CARGO_PKG_VERSION"), " (logiciel libre; +https://github.com/adrien654/localchunk)");
const MAX_REDIRECTS: usize = 5;
pub const TEXT_LIMIT: usize = 20 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Algo {
    Sha512,
    Sha256,
    Sha1,
    Md5,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hash {
    pub algo: Algo,
    pub value: String,
}

impl Hash {
    /// None si l'empreinte n'a pas exactement la forme attendue.
    pub fn new(algo: Algo, value: &str) -> Option<Self> {
        let len = match algo {
            Algo::Sha512 => 128,
            Algo::Sha256 => 64,
            Algo::Sha1 => 40,
            Algo::Md5 => 32,
        };
        (value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Self { algo, value: value.to_ascii_lowercase() })
    }

    pub fn strong(&self) -> bool {
        matches!(self.algo, Algo::Sha512 | Algo::Sha256)
    }

    pub fn label(&self) -> &'static str {
        match self.algo {
            Algo::Sha512 => "SHA512",
            Algo::Sha256 => "SHA256",
            Algo::Sha1 => "SHA1",
            Algo::Md5 => "MD5",
        }
    }
}

pub enum Hasher {
    Sha512(sha2::Sha512),
    Sha256(sha2::Sha256),
    Sha1(sha1::Sha1),
    Md5(md5::Md5),
}

impl Hasher {
    pub fn new(a: Algo) -> Self {
        match a {
            Algo::Sha512 => Self::Sha512(Default::default()),
            Algo::Sha256 => Self::Sha256(Default::default()),
            Algo::Sha1 => Self::Sha1(Default::default()),
            Algo::Md5 => Self::Md5(Default::default()),
        }
    }
    pub fn update(&mut self, b: &[u8]) {
        match self {
            Self::Sha512(h) => h.update(b),
            Self::Sha256(h) => h.update(b),
            Self::Sha1(h) => h.update(b),
            Self::Md5(h) => h.update(b),
        }
    }
    pub fn hex(self) -> String {
        let h = |b: &[u8]| crate::code::hex(b);
        match self {
            Self::Sha512(x) => h(&x.finalize()),
            Self::Sha256(x) => h(&x.finalize()),
            Self::Sha1(x) => h(&x.finalize()),
            Self::Md5(x) => h(&x.finalize()),
        }
    }
}

/// HTTPS et hôte exactement dans la liste, y compris après chaque redirection.
pub fn check_url(raw: &str) -> Result<Url> {
    let Ok(u) = Url::parse(raw) else {
        bail!("Adresse de téléchargement invalide."; "Réessaie plus tard ; si le problème persiste, la source officielle a peut-être changé.")
    };
    if u.scheme() != "https" {
        bail!("Téléchargement refusé : la source n'utilise pas HTTPS."; "Seules les sources officielles en HTTPS sont autorisées.");
    }
    let host = u.host_str().unwrap_or("");
    if !HOSTS.contains(&host) || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        bail!("Téléchargement refusé : « {0} » n'est pas une source officielle autorisée.", host; "Seules les sources officielles connues sont autorisées.");
    }
    Ok(u)
}

fn client() -> &'static Client {
    static C: OnceLock<Client> = OnceLock::new();
    C.get_or_init(|| {
        Client::builder()
            .user_agent(USER_AGENT)
            .https_only(true)
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            // Coupé seulement si plus RIEN n'arrive : un gros fichier lent mais actif n'est jamais interrompu.
            .read_timeout(Duration::from_secs(60))
            .build()
            .expect("client HTTPS")
    })
}

async fn follow(raw: &str) -> Result<Response> {
    let mut url = check_url(raw)?;
    for _ in 0..=MAX_REDIRECTS {
        let r = client().get(url.clone()).send().await.map_err(network)?;
        let s = r.status();
        if s.is_redirection() {
            let Some(next) = r.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok()) else {
                bail!("Le serveur de téléchargement a répondu de façon inattendue."; "Réessaie plus tard.")
            };
            url = check_url(next.as_str())?;
            continue;
        }
        return match s.as_u16() {
            200..=299 => Ok(r),
            404 => Err(err!("Fichier introuvable sur la source officielle."; "Cette version n'existe peut-être plus ; choisis-en une autre.")),
            429 => Err(err!("Trop de requêtes envoyées à la source officielle."; "Attends une minute puis réessaie.")),
            n => Err(err!("La source officielle a répondu avec une erreur ({0}).", n; "Réessaie dans quelques minutes.")),
        };
    }
    bail!("Trop de redirections lors du téléchargement."; "Réessaie plus tard.")
}

fn network(e: reqwest::Error) -> Error {
    Error { message: tr!("Connexion impossible."), hint: e.without_url().to_string(), definitive: false }
}

/// Nouvelles tentatives sur une coupure passagère, jamais sur un refus (empreinte fausse, fichier absent…).
async fn retry<T, F: Future<Output = Result<T>>>(mut f: impl FnMut() -> F) -> Result<T> {
    for i in 1.. {
        match f().await {
            Err(e) if !e.definitive && i < 3 => tokio::time::sleep(Duration::from_secs(2 * i)).await,
            r => return r,
        }
    }
    unreachable!()
}

pub async fn text(url: &str, max: usize) -> Result<String> {
    retry(|| async {
        let mut s = follow(url).await?.bytes_stream();
        let mut out = vec![];
        while let Some(c) = s.next().await {
            let c = c.map_err(network)?;
            if out.len() + c.len() > max {
                bail!("Réponse trop volumineuse."; "Réessaie plus tard.");
            }
            out.extend_from_slice(&c);
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    })
    .await
}

pub async fn json<T: DeserializeOwned>(url: &str) -> Result<T> {
    serde_json::from_str(&text(url, TEXT_LIMIT).await?).map_err(|_| err!("Réponse illisible de la source officielle."; "Réessaie plus tard."))
}

/// POST JSON vers une source autorisée. Aucune redirection suivie.
pub async fn post<T: DeserializeOwned>(url: &str, body: &serde_json::Value) -> Result<T> {
    let r = client().post(check_url(url)?).timeout(Duration::from_secs(20)).json(body).send().await.map_err(network)?;
    if r.status().as_u16() == 429 {
        bail!("Trop de requêtes envoyées à la source officielle."; "Attends une minute puis réessaie.");
    }
    if r.content_length().is_some_and(|n| n > 8 << 20) {
        bail!("Réponse trop volumineuse."; "Réessaie plus tard.");
    }
    serde_json::from_slice(&r.bytes().await.map_err(network)?).map_err(|_| err!("Réponse illisible de la source officielle."; "Réessaie plus tard."))
}

pub type Progress<'a> = &'a (dyn Fn(Option<f32>) + Send + Sync);

/// Télécharge à côté, vérifie, puis met en place. Empreinte fausse : le fichier n'existe jamais sous son vrai nom.
/// Renvoie le SHA-256 du fichier.
pub async fn file(url: &str, dest: &Path, expected: &Hash, size: Option<u64>, progress: Progress<'_>) -> Result<String> {
    retry(|| once(url, dest, expected, size, progress)).await
}

struct Partial(Option<PathBuf>);
impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

async fn once(url: &str, dest: &Path, expected: &Hash, size: Option<u64>, progress: Progress<'_>) -> Result<String> {
    const MAX: u64 = 1 << 30;
    let too_big = || err!("Fichier trop volumineux."; "Le fichier dépasse la taille maximale autorisée.");
    let r = follow(url).await?;
    let total = r.content_length().or(size).unwrap_or(0);
    if total > MAX {
        return Err(too_big());
    }
    tokio::fs::create_dir_all(dest.parent().expect("fichier dans un dossier")).await?;
    let tmp = fs_safe::sibling(dest, &format!("{}.part", fs_safe::random_hex(6)));
    let mut part = Partial(Some(tmp.clone()));
    let mut out = tokio::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).await?;
    let (mut h256, mut hexp) = (Hasher::new(Algo::Sha256), (expected.algo != Algo::Sha256).then(|| Hasher::new(expected.algo)));
    let (mut got, mut last) = (0u64, Instant::now());
    let mut s = r.bytes_stream();
    while let Some(c) = s.next().await {
        let c = c.map_err(network)?;
        got += c.len() as u64;
        if got > MAX {
            return Err(too_big());
        }
        h256.update(&c);
        if let Some(h) = &mut hexp {
            h.update(&c);
        }
        out.write_all(&c).await?;
        if last.elapsed() > Duration::from_millis(200) {
            last = Instant::now();
            progress((total > 0).then(|| (got as f32 / total as f32).min(1.0)));
        }
    }
    out.flush().await?;
    out.sync_all().await?;
    drop(out);
    let sha = h256.hex();
    if hexp.map_or_else(|| sha.clone(), Hasher::hex) != expected.value {
        bail!("Le fichier téléchargé ne correspond pas à l'empreinte officielle : il a été supprimé par sécurité."; "Le téléchargement a peut-être été corrompu. Réessaie ; si ça recommence, n'utilise pas cette version.");
    }
    if size.is_some_and(|n| n != got) {
        bail!("Le fichier téléchargé est incomplet."; "Réessaie le téléchargement.");
    }
    let to = dest.to_owned();
    tokio::task::spawn_blocking(move || fs_safe::rename_retry(&tmp, &to, 8)).await??;
    part.0 = None;
    progress(Some(1.0));
    Ok(sha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_refusees() {
        assert!(check_url("https://api.modrinth.com/v2/x").is_ok());
        for bad in [
            "http://api.modrinth.com/", "https://api.modrinth.com.evil.com/", "https://evil.com/?api.modrinth.com", "https://api.modrinth.com:444/", "https://a:b@api.modrinth.com/",
            "https://api.modrinth.com@evil.com/", "file:///c:/x", "https://127.0.0.1/", "https://API.modrinth.com./", "ftp://github.com/x", "",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn empreintes_strictes() {
        assert!(Hash::new(Algo::Sha1, &"aF".repeat(20)).is_some());
        for (a, v) in [(Algo::Sha256, "ab".repeat(20)), (Algo::Sha1, "zz".repeat(20)), (Algo::Md5, String::new()), (Algo::Sha512, "é".repeat(64))] {
            assert!(Hash::new(a, &v).is_none());
        }
        let mut h = Hasher::new(Algo::Md5);
        h.update(b"abc");
        assert_eq!(h.hex(), "900150983cd24fb0d6963f7d28e17f72");
    }
}
