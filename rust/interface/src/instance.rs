//! Une seule fenêtre à la fois. Un second lancement (ou un clic sur un lien localchunk://) prévient la première.
//!
//! Le canal porte un nom au hasard, écrit dans le dossier de l'utilisateur : un autre compte du PC ne peut ni
//! le deviner ni prendre sa place pour intercepter un code d'invitation.
use std::path::Path;
use tokio::sync::mpsc::UnboundedSender;

const MAX: usize = 512;

/// true = une fenêtre est déjà ouverte, elle a reçu le lien.
#[cfg(windows)]
pub fn hand_over(app: &str, dir: &Path, link: &str) -> bool {
    use std::io::Write;
    let Ok(name) = std::fs::read_to_string(dir.join("instance")) else { return false };
    let ok = name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit());
    // Le tuyau n'existe que tant que l'autre fenêtre vit : un fichier resté là après une coupure ne gêne pas.
    ok && std::fs::OpenOptions::new().write(true).open(format!(r"\\.\pipe\localchunk-{app}-{name}")).is_ok_and(|mut p| {
        let end = (0..=link.len().min(MAX)).rev().find(|i| link.is_char_boundary(*i)).unwrap_or(0);
        p.write_all(&link.as_bytes()[..end]).and_then(|()| p.flush()).is_ok()
    })
}

#[cfg(windows)]
pub async fn serve(app: &str, dir: &Path, tx: UnboundedSender<String>) -> std::io::Result<()> {
    use tokio::io::AsyncReadExt;
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(std::io::Error::other)?;
    let name = lc_coeur::code::hex(&raw);
    let path = format!(r"\\.\pipe\localchunk-{app}-{name}");
    let options = |first| ServerOptions::new().first_pipe_instance(first).reject_remote_clients(true).access_outbound(false).clone();
    let mut pipe = options(true).create(&path)?;
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("instance"), &name)?;
    loop {
        pipe.connect().await?;
        let next = options(false).create(&path)?;
        let mut old = std::mem::replace(&mut pipe, next);
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let read = async { (&mut old).take(MAX as u64).read_to_end(&mut buf).await };
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), read).await;
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
    }
}

#[cfg(unix)]
fn socket(dir: &Path) -> std::path::PathBuf {
    dir.join("instance.sock")
}

#[cfg(unix)]
pub fn hand_over(_: &str, dir: &Path, link: &str) -> bool {
    use std::io::Write;
    std::os::unix::net::UnixStream::connect(socket(dir)).is_ok_and(|mut s| s.write_all(&link.as_bytes()[..link.len().min(MAX)]).is_ok())
}

#[cfg(unix)]
pub async fn serve(_: &str, dir: &Path, tx: UnboundedSender<String>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::AsyncReadExt;
    std::fs::create_dir_all(dir)?;
    // Dossier réservé à cet utilisateur : personne d'autre n'atteint la prise.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let _ = std::fs::remove_file(socket(dir));
    let l = tokio::net::UnixListener::bind(socket(dir))?;
    loop {
        let (s, _) = l.accept().await?;
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), s.take(MAX as u64).read_to_end(&mut buf)).await;
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
    }
}

/// Verrou du dossier de données. Juste après une mise à jour, l'ancienne application finit de se fermer : on l'attend.
pub fn lock(data: &Path) -> Option<std::fs::File> {
    let updated = std::env::args().skip(1).any(|a| a == UPDATED);
    let start = std::time::Instant::now();
    loop {
        let f = try_lock(data);
        if f.is_some() || !updated || start.elapsed().as_secs() >= 30 {
            return f;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
pub use lc_coeur::update::UPDATED;

/// Une seule application par dossier de données, version 1.x comprise : deux gestionnaires des mêmes mondes les
/// abîmeraient. Le fichier est celui que la version 1.x verrouille elle-même.
#[cfg(windows)]
fn try_lock(data: &Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::create_dir_all(data).ok()?;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    std::fs::OpenOptions::new().create(true).write(true).truncate(false).share_mode(0).custom_flags(DELETE_ON_CLOSE).open(data.join("lockfile")).ok()
}

#[cfg(not(windows))]
fn try_lock(data: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(data).ok()?;
    // Version 1.x : lien « SingletonLock » vers « machine-pid ».
    let old = std::fs::read_link(data.join("SingletonLock")).ok().and_then(|l| l.to_string_lossy().rsplit('-').next()?.parse::<u32>().ok());
    if old.is_some_and(|p| Path::new(&format!("/proc/{p}")).exists()) {
        return None;
    }
    let f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(data.join("verrou")).ok()?;
    f.try_lock().is_ok().then_some(f)
}
