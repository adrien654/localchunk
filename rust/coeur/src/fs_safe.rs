//! Fichiers : chemins confinés, écritures complètes ou rien, parcours sans suivre les liens.
use crate::text::Result;
use crate::{bail, err};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fs::{self, Metadata};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;

/// Lien symbolique ou jonction Windows : jamais suivi.
pub fn is_link(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        m.file_type().is_symlink() || m.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    m.file_type().is_symlink()
}

/// `child` est `parent` ou se trouve dedans, sans toucher au disque (« .. » résolus, casse ignorée sous Windows).
pub fn is_inside(parent: &Path, child: &Path) -> bool {
    let norm = |p: &Path| {
        let mut out = vec![];
        for c in p.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !matches!(out.pop(), Some(_)) {
                        return None;
                    }
                }
                c => {
                    let s = c.as_os_str().to_string_lossy().into_owned();
                    out.push(if cfg!(windows) { s.to_lowercase() } else { s });
                }
            }
        }
        Some(out)
    };
    match (norm(parent), norm(child)) {
        (Some(p), Some(c)) => p.len() <= c.len() && p[..] == c[..p.len()],
        _ => false,
    }
}

pub fn is_reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    matches!(base.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || (base.len() == 4 && (base.starts_with("com") || base.starts_with("lpt")) && base.as_bytes()[3].is_ascii_digit() && base.as_bytes()[3] != b'0')
}

/// Nom de fichier ou de dossier acceptable partout : pas de « .. », de flux NTFS, de nom réservé, de point final.
pub fn safe_part(p: &str) -> bool {
    !p.is_empty() && p != "." && p != ".." && !is_reserved_name(p) && !p.ends_with(['.', ' ']) && !p.chars().any(|c| c < ' ' || "<>:\"|?*\\/".contains(c))
}

/// Chemin relatif donné par l'utilisateur, résolu sous `root` : aucun moyen d'en sortir, aucun lien sur le trajet.
pub fn confined(root: &Path, relative: &str) -> Result<PathBuf> {
    let out = || err!("Chemin refusé : il sort du dossier du serveur."; "Choisis un fichier à l'intérieur du dossier du serveur.");
    if relative.len() > 1024 {
        bail!("Chemin invalide."; "Choisis un fichier dans la liste.");
    }
    let norm = relative.replace('\\', "/");
    if norm.starts_with('/') || norm.contains([':', '\0']) {
        return Err(out());
    }
    let mut cur = fs::canonicalize(root)?;
    for part in norm.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if !safe_part(part) {
            return Err(out());
        }
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(m) if is_link(&m) => bail!("Lien symbolique refusé."; "Pour ta sécurité, les liens et jonctions ne sont pas suivis dans le dossier du serveur."),
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(cur)
}

/// Nom de dossier sûr tiré d'un nom affiché.
pub fn folder_name(name: &str) -> String {
    let kept: String = name.nfkd().filter(|c| c.is_ascii_alphanumeric() || " _-".contains(*c)).collect();
    let s: String = kept.split_whitespace().collect::<Vec<_>>().join("-").chars().take(40).collect();
    if s.is_empty() || is_reserved_name(&s) { "serveur".into() } else { s }
}

pub fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("générateur aléatoire du système indisponible");
    crate::code::hex(&b)
}

/// Un antivirus peut verrouiller un fichier un court instant : quelques nouvelles tentatives.
pub fn rename_retry(from: &Path, to: &Path, tries: u32) -> std::io::Result<()> {
    for i in 1.. {
        match fs::rename(from, to) {
            Err(e) if i < tries && matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ResourceBusy | ErrorKind::Other) => std::thread::sleep(Duration::from_millis(150 * u64::from(i))),
            r => return r,
        }
    }
    unreachable!()
}

/// Fichier complet écrit à côté, puis mis en place d'un coup : une coupure ne laisse jamais un fichier à moitié écrit.
pub fn write_atomic(file: &Path, data: &[u8]) -> Result<()> {
    if let Some(d) = file.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = sibling(file, &format!("{}.tmp", random_hex(6)));
    let done = (|| {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        replace(&tmp, file)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(done?)
}

pub fn sibling(file: &Path, ext: &str) -> PathBuf {
    let mut n = file.file_name().unwrap_or_default().to_owned();
    n.push(".");
    n.push(ext);
    file.with_file_name(n)
}

/// Sous Windows, un fichier gardé ouvert ne peut pas être écrasé mais peut être renommé : Paper garde
/// server.properties ouvert après « whitelist on ».
fn replace(tmp: &Path, file: &Path) -> std::io::Result<()> {
    let Err(e) = rename_retry(tmp, file, 3) else { return Ok(()) };
    if !cfg!(windows) || !file.is_file() {
        return Err(e);
    }
    let old = sibling(tmp, "ancien.tmp");
    rename_retry(file, &old, 8)?;
    if let Err(e) = rename_retry(tmp, file, 8) {
        let _ = fs::rename(&old, file);
        return Err(e);
    }
    let _ = fs::remove_file(&old);
    Ok(())
}

pub fn write_json(file: &Path, v: &impl Serialize) -> Result<()> {
    write_atomic(file, &serde_json::to_vec_pretty(v)?)
}

/// None = fichier absent. Une erreur de lecture ou de format n'est jamais prise pour « vide ».
pub fn read_json<T: DeserializeOwned>(file: &Path) -> Result<Option<T>> {
    match fs::read(file) {
        Ok(b) => Ok(Some(serde_json::from_slice(&b)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn remove_dir(p: &Path) -> Result<()> {
    for i in 0u64.. {
        match fs::remove_dir_all(p) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) if i >= 5 => return Err(e.into()),
            Err(_) => std::thread::sleep(Duration::from_millis(200 * (i + 1))),
        }
    }
    unreachable!()
}

pub fn sha256_file(p: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(crate::code::hex(&h.finalize())),
            n => h.update(&buf[..n]),
        }
    }
}

/// Empreintes de beaucoup de fichiers, sur plusieurs cœurs. Le résultat garde l'ordre d'entrée.
pub fn sha256_many(files: &[PathBuf]) -> std::io::Result<Vec<String>> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 6)).min(files.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(vec![String::new(); files.len()]);
    std::thread::scope(|s| {
        let work: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| -> std::io::Result<()> {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(f) = files.get(i) else { return Ok(()) };
                        let h = sha256_file(f)?;
                        out.lock().unwrap()[i] = h;
                    }
                })
            })
            .collect();
        work.into_iter().try_for_each(|w| w.join().expect("calcul d'empreinte"))
    })?;
    Ok(out.into_inner().unwrap())
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub abs: PathBuf,
    /// Séparateur « / » sur tous les systèmes.
    pub rel: String,
    pub size: u64,
}

/// Tous les fichiers d'un dossier. Les liens et jonctions sont ignorés et donnés à `link`.
pub fn walk(root: &Path, exclude: &dyn Fn(&str, bool) -> bool, link: &mut dyn FnMut(&str)) -> std::io::Result<Vec<Entry>> {
    let mut out = vec![];
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel_dir)) = stack.pop() {
        for e in fs::read_dir(&dir)? {
            let e = e?;
            let Ok(name) = e.file_name().into_string() else { continue };
            let rel = if rel_dir.is_empty() { name } else { format!("{rel_dir}/{name}") };
            let m = fs::symlink_metadata(e.path())?;
            if is_link(&m) {
                link(&rel);
            } else if m.is_dir() {
                if !exclude(&rel, true) {
                    stack.push((e.path(), rel));
                }
            } else if m.is_file() && !exclude(&rel, false) {
                out.push(Entry { abs: e.path(), rel, size: m.len() });
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

pub fn copy_dir(src: &Path, dst: &Path, exclude: &dyn Fn(&str, bool) -> bool) -> Result<()> {
    fs::create_dir_all(dst)?;
    for f in walk(src, exclude, &mut |_| ())? {
        let to = join_rel(dst, &f.rel);
        fs::create_dir_all(to.parent().expect("fichier dans un dossier"))?;
        fs::copy(&f.abs, &to)?;
    }
    Ok(())
}

pub fn join_rel(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chemins_confines() {
        let d = std::env::temp_dir().join(format!("lc-fs-{}", random_hex(4)));
        fs::create_dir_all(d.join("config")).unwrap();
        fs::write(d.join("config/a.yml"), "x").unwrap();
        assert!(confined(&d, "config/a.yml").unwrap().is_file());
        assert!(confined(&d, "config\\nouveau.yml").is_ok());
        for bad in ["../x", "config/../../x", "/etc/passwd", "C:\\Windows", "\\\\srv\\x", "a:b", "nul", "config/COM1.txt", "a./b", "x /y", "a\0b", "config/..", "a|b"] {
            assert!(confined(&d, bad).is_err(), "{bad:?}");
        }
        #[cfg(windows)]
        {
            let cible = std::env::temp_dir();
            let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(d.join("jonction")).arg(&cible).output().unwrap().status.success();
            assert!(ok && confined(&d, "jonction/x.txt").is_err(), "jonction suivie");
            let mut links = vec![];
            assert_eq!(walk(&d, &|_, _| false, &mut |l| links.push(l.to_owned())).unwrap().len(), 1);
            assert_eq!(links, ["jonction"]);
            fs::remove_dir(d.join("jonction")).unwrap();
        }
        remove_dir(&d).unwrap();
    }

    #[test]
    fn dans_ou_dehors() {
        let r = Path::new(if cfg!(windows) { "C:\\serveurs" } else { "/serveurs" });
        assert!(is_inside(r, &r.join("a")) && is_inside(r, r) && is_inside(r, &r.join("a/../b")));
        assert!(!is_inside(r, &r.join("../autre")) && !is_inside(r, Path::new("ailleurs")) && !is_inside(&r.join("a"), &r.join("ab")));
    }

    #[test]
    fn noms_de_dossier() {
        for (a, b) in [("Été à deux !", "Ete-a-deux"), ("../../x", "x"), ("con", "serveur"), ("日本", "serveur"), (" a  b ", "a-b")] {
            assert_eq!(folder_name(a), b);
        }
    }

    #[test]
    fn ecriture_complete_meme_fichier_ouvert() {
        let d = std::env::temp_dir().join(format!("lc-fs-{}", random_hex(4)));
        let f = d.join("a.txt");
        write_atomic(&f, b"un").unwrap();
        let garde = fs::File::open(&f).unwrap();
        write_atomic(&f, b"deux").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"deux");
        drop(garde);
        assert!(fs::read_dir(&d).unwrap().count() <= 2);
        remove_dir(&d).unwrap();
    }
}
