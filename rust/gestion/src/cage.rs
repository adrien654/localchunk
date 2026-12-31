use crate::system::RUNTIME_DIR;
use std::path::{Path, PathBuf};

pub struct Cage {
    pub id: [u32; 4],
    pub dir: PathBuf,
    pub read: Vec<PathBuf>,
    pub children: bool,
    pub memory_mb: Option<u64>,
    pub deep: bool,
    pub raw: bool,
    pub extra: Vec<String>,
}

impl Cage {
    pub fn new(id: &str, dir: &Path, read: Vec<PathBuf>) -> Self {
        let raw: Vec<u8> = id.bytes().filter(u8::is_ascii_hexdigit).collect();
        let part = |i: usize| raw.get(i * 8..i * 8 + 8).and_then(|b| u32::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok()).unwrap_or(0);
        Self { id: [part(0), part(1), part(2), part(3)], dir: dir.into(), read, children: false, memory_mb: None, deep: false, raw: false, extra: vec![] }
    }

    pub fn home(&self) -> PathBuf {
        self.dir.join(RUNTIME_DIR).join("maison")
    }

    pub fn secure(&self) -> std::io::Result<()> {
        let home = self.home();
        if std::fs::symlink_metadata(&home).is_ok() {
            crate::fs_safe::remove_dir(&home).map_err(|e| std::io::Error::other(e.message))?;
        }
        std::fs::create_dir_all(home.join("tmp"))?;
        #[cfg(windows)]
        if self.deep { std::fs::create_dir_all(home.join("Packages").join(crate::cage_windows::profile_name(self)).join("AC").join("Temp"))?; }
        secure(self)
    }

    pub fn environment(&self, inside: &Path) -> Vec<(String, String)> {
        let home = inside.join(RUNTIME_DIR).join("maison");
        let (home, tmp) = (home.to_string_lossy().into_owned(), home.join("tmp").to_string_lossy().into_owned());
        let keep: &[&str] = if cfg!(windows) { &["SystemRoot", "windir", "SystemDrive", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS", "PATHEXT"] } else { &["LANG", "LC_ALL", "TZ"] };
        let mut v: Vec<(String, String)> = keep.iter().filter_map(|k| Some(((*k).to_owned(), std::env::var(k).ok()?))).collect();
        let own: &[(&str, &String)] = if cfg!(windows) { &[("TEMP", &tmp), ("TMP", &tmp), ("USERPROFILE", &home), ("APPDATA", &home), ("LOCALAPPDATA", &home)] } else { &[("HOME", &home), ("TMPDIR", &tmp)] };
        v.extend(own.iter().map(|(k, x)| ((*k).to_owned(), (*x).clone())));
        let user = if cfg!(windows) { "USERNAME" } else { "USER" };
        v.push((user.into(), "minecraft".into()));
        v
    }

    pub fn jvm(&self, inside: &Path) -> Vec<String> {
        if self.raw { return vec![]; }
        let home = inside.join(RUNTIME_DIR).join("maison");
        let mut v = vec![format!("-Duser.home={}", home.display()), format!("-Djava.io.tmpdir={}", home.join("tmp").display()), "-Duser.name=minecraft".into(), "-XX:-UsePerfData".into()];
        v.extend(self.extra.iter().cloned());
        v
    }
}

#[cfg(windows)]
pub use crate::cage_windows::{Child, Door, forget, secure, spawn};
#[cfg(target_os = "linux")]
pub use crate::cage_linux::{confine, secure};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_identite_par_serveur() {
        let a = Cage::new("00000001-1111-4111-8111-1111111111ff", Path::new("x"), vec![]);
        assert_eq!(a.id, [1, 0x1111_4111, 0x8111_1111, 0x1111_11ff]);
        assert!(a.environment(&a.dir).iter().all(|(k, v)| !["USERPROFILE", "HOME", "APPDATA", "TEMP"].contains(&k.as_str()) || v.contains("maison")));
    }
}
