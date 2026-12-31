use std::io::Result;
use std::path::PathBuf;

pub const QUIET: &str = "--demarrage";

fn program() -> Result<PathBuf> {
    match std::env::var_os("APPIMAGE").filter(|p| cfg!(target_os = "linux") && !p.is_empty()) {
        Some(p) => Ok(p.into()),
        None => std::env::current_exe(),
    }
}

pub fn asked() -> bool {
    std::env::args().skip(1).any(|a| a == QUIET)
}

pub fn refresh(name: &str) -> Result<()> {
    if os::kept(name).is_some_and(|k| program().and_then(|p| os::line(&p)).is_ok_and(|l| l != k)) { os::write(name, &os::line(&program()?)?)?; }
    Ok(())
}

pub fn on(name: &str) -> bool {
    os::kept(name).is_some() && !os::blocked(name)
}

pub fn set(name: &str, on: bool) -> Result<()> {
    if on { os::write(name, &os::line(&program()?)?)?; os::unblock(name) } else { os::remove(name) }
}

#[cfg(windows)]
mod os {
    use super::QUIET;
    use std::io::{Error, Result};
    use std::path::Path;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};

    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const CHOICE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    fn status(code: u32) -> Result<()> {
        if code == 0 { Ok(()) } else { Err(Error::from_raw_os_error(code as i32)) }
    }
    pub fn line(program: &Path) -> Result<String> {
        Ok(format!("\"{}\" {QUIET}", program.to_str().ok_or_else(|| Error::other("chemin"))?))
    }
    pub fn kept(name: &str) -> Option<String> {
        let mut b = vec![0u16; 2048];
        let mut n = (b.len() * 2) as u32;
        status(unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), b.as_mut_ptr().cast(), &mut n) }).ok()?;
        Some(String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
    }
    pub fn blocked(name: &str) -> bool {
        let mut b = [0u8; 64];
        let mut n = b.len() as u32;
        let read = status(unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(CHOICE).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_BINARY, null_mut(), b.as_mut_ptr().cast(), &mut n) });
        read.is_ok() && b[0] & 1 == 1
    }
    pub fn write(name: &str, line: &str) -> Result<()> {
        let v = wide(line);
        status(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(name).as_ptr(), REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32) })
    }
    fn delete(key: &str, name: &str) -> Result<()> {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            code => status(code),
        }
    }
    pub fn unblock(name: &str) -> Result<()> {
        delete(CHOICE, name)
    }
    pub fn remove(name: &str) -> Result<()> {
        delete(RUN, name)?;
        unblock(name)
    }
}

#[cfg(not(windows))]
mod os {
    use super::QUIET;
    use std::io::{Error, ErrorKind, Result};
    use std::path::{Path, PathBuf};

    fn file(name: &str) -> Result<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config"))).ok_or_else(|| Error::other("HOME"))?;
        Ok(base.join("autostart").join(format!("{}.desktop", name.to_lowercase().replace(' ', "-"))))
    }
    pub fn line(program: &Path) -> Result<String> {
        let p = program.to_str().filter(|p| !p.contains(char::is_control)).ok_or_else(|| Error::other("chemin"))?;
        let quoted: String = p.chars().flat_map(|c| match c { '\\' => "\\\\\\\\".chars().collect::<Vec<_>>(), '"' | '`' | '$' => vec!['\\', '\\', c], '%' => vec!['%', '%'], c => vec![c] }).collect();
        Ok(format!("\"{quoted}\" {QUIET}"))
    }
    pub fn kept(name: &str) -> Option<String> {
        std::fs::read_to_string(file(name).ok()?).ok()?.lines().find_map(|l| l.strip_prefix("Exec=").map(str::to_owned))
    }
    pub fn blocked(name: &str) -> bool {
        file(name).and_then(std::fs::read_to_string).is_ok_and(|t| t.lines().any(|l| matches!(l.trim(), "Hidden=true" | "X-GNOME-Autostart-enabled=false")))
    }
    pub fn write(name: &str, line: &str) -> Result<()> {
        let f = file(name)?;
        std::fs::create_dir_all(f.parent().ok_or_else(|| Error::other("dossier"))?)?;
        std::fs::write(f, ["[Desktop Entry]", "Type=Application", &format!("Name={name}"), &format!("Exec={line}"), "Terminal=false", ""].join("\n"))
    }
    pub fn unblock(_: &str) -> Result<()> {
        Ok(())
    }
    pub fn remove(name: &str) -> Result<()> {
        match std::fs::remove_file(file(name)?) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_coche_et_se_decoche() {
        let name = format!("LocalChunk essai {}", std::process::id());
        assert!(!on(&name));
        set(&name, true).unwrap();
        assert!(on(&name));
        assert!(os::kept(&name).unwrap().ends_with(QUIET));
        os::write(&name, "ancien").unwrap();
        refresh(&name).unwrap();
        assert_eq!(os::kept(&name), Some(os::line(&program().unwrap()).unwrap()));
        set(&name, false).unwrap();
        refresh(&name).unwrap();
        assert!(!on(&name) && os::kept(&name).is_none());
    }
}
