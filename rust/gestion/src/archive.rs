//! Archives zip : création, lecture, et extraction protégée (chemins piégés, liens, bombes, doublons).
use crate::fs_safe::{Entry, join_rel, safe_part};
use crate::text::{Error, Result};
use crate::{bail, err};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub struct Limits {
    pub entries: usize,
    pub bytes: u64,
}
pub const LIMITS: Limits = Limits { entries: 200_000, bytes: 50 << 30 };
const MAX_RATIO: u64 = 200;

fn unreadable<E>(_: E) -> Error {
    err!("Archive illisible ou abîmée."; "Vérifie que le fichier est bien une archive .zip complète.")
}

pub fn open(file: &Path) -> Result<ZipArchive<BufReader<File>>> {
    ZipArchive::new(BufReader::new(File::open(file)?)).map_err(unreadable)
}

/// Nom d'entrée sûr, ou refus de toute l'archive.
pub fn check_name(name: &str) -> Result<Vec<&str>> {
    let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
    if name.starts_with('/') || name.contains(['\\', ':', '\0']) || parts.iter().any(|p| !safe_part(p)) {
        bail!("Archive refusée par sécurité : un fichier essaie de sortir du dossier de destination (« {0} »).", name.chars().take(80).collect::<String>(); "N'utilise pas cette archive : elle est peut-être malveillante ou abîmée.");
    }
    Ok(parts)
}

/// `dest` doit être vide ou absent. Renvoie les fichiers écrits.
pub fn extract(zip: &Path, dest: &Path, limits: &Limits, progress: &dyn Fn(f32)) -> Result<Vec<String>> {
    std::fs::create_dir_all(dest)?;
    if std::fs::read_dir(dest)?.next().is_some() {
        return Err(Error::technical("destination non vide"));
    }
    let mut z = open(zip)?;
    let n = z.len();
    if n > limits.entries {
        bail!("Archive refusée par sécurité : elle contient trop de fichiers ({0}).", n; "Cette archive dépasse les limites de sécurité.");
    }
    let (mut seen, mut written, mut total) = (HashSet::new(), vec![], 0u64);
    for i in 0..n {
        let mut e = z.by_index(i).map_err(unreadable)?;
        let name = e.name().map_err(unreadable)?.into_owned();
        let parts = check_name(&name)?;
        if e.is_symlink() || e.unix_mode().is_some_and(|m| !matches!(m & 0o170_000, 0 | 0o100_000 | 0o040_000)) {
            bail!("Archive refusée par sécurité : elle contient un lien symbolique (« {0} »).", name.chars().take(80).collect::<String>(); "Les liens ne sont pas autorisés dans une archive importée.");
        }
        if parts.is_empty() {
            continue;
        }
        let rel = parts.join("/");
        let to = join_rel(dest, &rel);
        // Windows ne distingue pas majuscules et minuscules : deux fichiers pourraient s'écraser.
        if !seen.insert(rel.to_lowercase()) && !e.is_dir() {
            bail!("Archive refusée par sécurité : fichier en double (« {0} »).", rel.chars().take(80).collect::<String>(); "Cette archive est incohérente.");
        }
        if e.is_dir() {
            std::fs::create_dir_all(&to)?;
            continue;
        }
        let bomb = || err!("Archive refusée par sécurité : elle serait trop volumineuse une fois décompressée."; "Cette archive dépasse les limites de sécurité (zip bomb possible).");
        let size = e.size();
        total = total.checked_add(size).filter(|t| *t <= limits.bytes).ok_or_else(bomb)?;
        if size > 1 << 20 && size / e.compressed_size().max(1) > MAX_RATIO {
            return Err(bomb());
        }
        std::fs::create_dir_all(to.parent().expect("fichier dans un dossier"))?;
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
        // Taille réelle comparée à la taille annoncée, octet par octet : une annonce mensongère ne passe pas.
        let got = std::io::copy(&mut (&mut e).take(size + 1), &mut out).map_err(unreadable)?;
        if got != size {
            bail!("Archive refusée par sécurité : taille réelle différente de la taille annoncée."; "N'utilise pas cette archive.");
        }
        written.push(rel);
        progress((i + 1) as f32 / n as f32);
    }
    Ok(written)
}

/// Déjà compressés : rangés tels quels, beaucoup plus vite.
const STORED: &[&str] = &["mca", "mcc", "jar", "zip", "png", "jpg", "gz", "ogg", "dat", "nbt", "7z"];

pub fn create(files: &[Entry], extra: &[(&str, &[u8])], out: &Path, progress: &dyn Fn(f32)) -> Result<()> {
    let mut z = ZipWriter::new(BufWriter::new(std::fs::OpenOptions::new().write(true).create_new(true).open(out)?));
    let zip = |e: zip::result::ZipError| Error::technical(e);
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(4));
    for (name, data) in extra {
        z.start_file(*name, packed).map_err(zip)?;
        z.write_all(data)?;
    }
    for (i, f) in files.iter().enumerate() {
        check_name(&f.rel)?;
        let ext = f.rel.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
        let o = if STORED.contains(&ext.as_str()) { packed.compression_method(CompressionMethod::Stored).compression_level(None) } else { packed };
        z.start_file(f.rel.as_str(), o.large_file(f.size > u64::from(u32::MAX) - 1024)).map_err(zip)?;
        std::io::copy(&mut File::open(&f.abs)?, &mut z)?;
        if i % 50 == 0 {
            progress(i as f32 / files.len() as f32);
        }
    }
    z.finish().map_err(zip)?.into_inner().map_err(|e| Error::technical(e.error()))?.sync_all()?;
    Ok(())
}

/// Une entrée texte, ou None si elle n'existe pas.
pub fn read_text(zip: &Path, name: &str, max: u64) -> Result<Option<String>> {
    let mut z = open(zip)?;
    let Some(i) = z.index_for_name(name) else { return Ok(None) };
    let mut out = vec![];
    z.by_index(i).map_err(unreadable)?.take(max + 1).read_to_end(&mut out).map_err(unreadable)?;
    if out.len() as u64 > max {
        return Err(Error::technical("entrée trop grosse"));
    }
    Ok(Some(String::from_utf8_lossy(&out).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_safe::{random_hex, remove_dir, walk};

    fn make(dir: &Path, items: &[(&str, &[u8])]) -> std::path::PathBuf {
        let p = dir.join(format!("{}.zip", random_hex(4)));
        let mut z = ZipWriter::new(File::create(&p).unwrap());
        for (n, d) in items {
            z.start_file(*n, SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
        p
    }

    #[test]
    fn archives_piegees() {
        let d = std::env::temp_dir().join(format!("lc-zip-{}", random_hex(4)));
        std::fs::create_dir_all(&d).unwrap();
        let zeros = vec![0u8; 30 << 20];
        for bad in [
            &[("../evil.txt", &b"x"[..])][..], &[("/abs.txt", b"x")], &[("C:/x", b"x")], &[("a\\..\\b", b"x")], &[("dir/../../x", b"x")], &[("nul", b"x")], &[("a:flux", b"x")],
            &[("A.txt", b"1"), ("a.TXT", b"2")], &[("fin.", b"x")], &[("bombe", &zeros)],
        ] {
            let z = make(&d, bad);
            let out = d.join(random_hex(4));
            assert!(extract(&z, &out, &LIMITS, &|_| ()).is_err(), "{:?}", bad[0].0);
        }
        // Lien symbolique.
        let p = d.join("lien.zip");
        let mut z = ZipWriter::new(File::create(&p).unwrap());
        z.add_symlink("lien", "/etc/passwd", SimpleFileOptions::default()).unwrap();
        z.finish().unwrap();
        assert!(extract(&p, &d.join("l"), &LIMITS, &|_| ()).is_err());
        assert!(!d.parent().unwrap().join("evil.txt").exists());
        let z = make(&d, &[("a", b"1"), ("b", b"2"), ("c", b"3")]);
        assert!(extract(&z, &d.join("t"), &Limits { entries: 2, bytes: 99 }, &|_| ()).is_err());
        remove_dir(&d).unwrap();
    }

    #[test]
    fn aller_retour() {
        let d = std::env::temp_dir().join(format!("lc-zip-{}", random_hex(4)));
        for (n, c) in [("monde/région/r.0.mca", "abc"), ("été.txt", "é"), ("vide.txt", "")] {
            crate::fs_safe::write_atomic(&d.join("s").join(n), c.as_bytes()).unwrap();
        }
        let files = walk(&d.join("s"), &|_, _| false, &mut |_| ()).unwrap();
        create(&files, &[("m.json", b"{}")], &d.join("x.zip"), &|_| ()).unwrap();
        assert_eq!(read_text(&d.join("x.zip"), "m.json", 10).unwrap().as_deref(), Some("{}"));
        assert_eq!(extract(&d.join("x.zip"), &d.join("o"), &LIMITS, &|_| ()).unwrap().len(), 4);
        assert_eq!(std::fs::read_to_string(d.join("o/monde/région/r.0.mca")).unwrap(), "abc");
        remove_dir(&d).unwrap();
    }
}
