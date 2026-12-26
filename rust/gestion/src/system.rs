//! Ce PC : mémoire, ports, réseau local, pare-feu, processus.
use crate::text::{Error, Result};
use crate::{bail, tr};
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sysinfo::{Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tokio::process::Command;

/// Mémoire toujours laissée au système.
pub const RESERVED_RAM_MB: u64 = 2048;
pub const RUNTIME_DIR: &str = ".mcmanager-runtime";

pub fn total_ram_mb() -> u64 {
    static T: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *T.get_or_init(|| {
        let mut s = System::new();
        s.refresh_memory();
        s.total_memory() >> 20
    })
}

pub fn port_free(port: u16) -> bool {
    [Ipv4Addr::UNSPECIFIED, Ipv4Addr::LOCALHOST].iter().all(|h| TcpListener::bind((*h, port)).is_ok())
}

pub fn free_port(taken: &[u16]) -> Result<u16> {
    (25565..=25665).find(|p| !taken.contains(p) && port_free(*p)).ok_or_else(|| Error::new(tr!("Aucun port libre"), ""))
}

/// Sans fenêtre noire sous Windows.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c.kill_on_drop(false);
    c
}

/// Dossier de Windows vérifié : la variable %SystemRoot% peut être redéfinie par un autre programme, et PowerShell
/// est parfois lancé avec l'accord administrateur.
pub fn system32() -> PathBuf {
    let v = std::env::var("SystemRoot").unwrap_or_default();
    let b = v.as_bytes();
    let ok = b.len() == 10 && b[0].is_ascii_alphabetic() && v[1..].eq_ignore_ascii_case(":\\Windows");
    PathBuf::from(if ok { v } else { "C:\\Windows".into() }).join("System32")
}

/// Script fixe ; les valeurs variables passent par des variables d'environnement, jamais dans le texte.
async fn powershell(script: &str, limit: Duration) -> Option<(i32, String)> {
    let mut c = command(system32().join("WindowsPowerShell\\v1.0\\powershell.exe"));
    // PSModulePath de PowerShell 7 : Windows PowerShell ne trouverait plus ses propres commandes.
    c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script]).env_remove("PSModulePath").stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(limit, c.output()).await.ok()?.ok()?;
    Some((out.status.code()?, String::from_utf8_lossy(&out.stdout).into_owned()))
}

/// Droits administrateur : LocalChunk refuse, les mods auraient alors tout le PC.
#[cfg(windows)]
pub use crate::windows::elevated;
#[cfg(unix)]
pub fn elevated() -> bool {
    std::fs::metadata("/proc/self").is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0)
}

/// Pas de mise en veille ni d'arrêt brutal du PC tant qu'un serveur tourne. Garder la valeur rendue.
#[cfg(unix)]
pub fn inhibit(reason: &str) -> Option<std::process::Child> {
    // Le verrou tombe tout seul si LocalChunk disparaît : la commande attend la fin de son entrée.
    std::process::Command::new("systemd-inhibit")
        .args(["--what=sleep:shutdown", "--mode=block", "--who=LocalChunk", &format!("--why={reason}"), "cat"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

/// Ce PID est-il encore le Java de CE serveur ? Un PID est réattribué par le système, et un mod peut écrire ce
/// qu'il veut dans le fichier « pid » : « Forcer l'arrêt » ne doit jamais fermer un autre programme.
/// Il faut : un Java installé par l'application, lancé au moment où le fichier a été écrit, dans ce dossier.
pub fn is_our_java(pid: u32, dir: &Path, runtimes: &Path) -> bool {
    let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let Ok(written) = std::fs::metadata(dir.join(RUNTIME_DIR).join("pid")).and_then(|m| m.modified()).map(secs) else { return false };
    let mut s = System::new();
    let kind = ProcessRefreshKind::nothing().with_exe(UpdateKind::Always).with_cwd(UpdateKind::Always);
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true, kind);
    let Some(p) = s.process(Pid::from_u32(pid)) else { return false };
    let same = |a: &Path, b: &Path| matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b);
    let exe = p.exe().and_then(|e| std::fs::canonicalize(e).ok());
    let ours = exe.zip(std::fs::canonicalize(runtimes).ok()).is_some_and(|(e, r)| e.starts_with(r) && e.file_stem().is_some_and(|n| n == "java"));
    ours && p.start_time().abs_diff(written) < 60 && p.cwd().is_none_or(|c| same(c, dir))
}

pub fn kill(pid: u32) -> bool {
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true, ProcessRefreshKind::nothing());
    s.process(Pid::from_u32(pid)).is_some_and(|p| p.kill())
}

// ---------------------------------------------------------------------------
// Réseau local
// ---------------------------------------------------------------------------
/// Adresses privées des vraies cartes réseau, la plus probable d'abord (Wi-Fi, puis Ethernet).
pub fn private_ips() -> Vec<String> {
    const VIRTUAL: &[&str] = &["vethernet", "virtualbox", "vmware", "hyper-v", "wsl", "loopback", "tailscale", "zerotier", "vpn", "tap", "bluetooth", "docker", "veth", "br-"];
    // Noms des cartes virtuelles sous Linux (machines virtuelles, conteneurs, VPN).
    const UNIX: &[&str] = &["virbr", "tun", "wg", "lxc", "podman", "docker", "veth", "br-"];
    let mut out: Vec<(i32, String)> = vec![];
    for (name, n) in &Networks::new_with_refreshed_list() {
        let name = name.to_lowercase();
        if cfg!(unix) && (name == "lo" || UNIX.iter().any(|v| name.starts_with(v))) { continue; }
        for ip in n.ip_networks() {
            if let IpAddr::V4(a) = ip.addr
                && a.is_private()
            {
                let mut score = if VIRTUAL.iter().any(|v| name.contains(v)) { 0 } else { 2 };
                score += if ["wi-fi", "wifi", "wlan", "sans fil", "wlp"].iter().any(|v| name.contains(v)) { 2 } else { 0 };
                score += i32::from(a.octets()[0] == 192);
                out.push((-score, a.to_string()));
            }
        }
    }
    out.sort();
    out.dedup();
    out.into_iter().map(|(_, a)| a).collect()
}

/// Un des réseaux connectés est-il « public » pour Windows ? La règle de pare-feu n'y ouvre rien.
pub async fn on_public_network() -> bool {
    cfg!(windows) && powershell("(Get-NetConnectionProfile).NetworkCategory | ForEach-Object { $_.ToString() }", Duration::from_secs(15)).await.is_some_and(|(_, o)| { let mut l = o.lines().map(str::trim).filter(|l| !l.is_empty()).peekable(); l.peek().is_some() && l.all(|l| l == "Public") })
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct OpenPort {
    pub proto: &'static str,
    pub address: IpAddr,
    pub port: u16,
}

/// Ports ouverts par un serveur (plugin ou mod avec une carte web, un chat vocal…).
pub fn open_ports(pid: u32) -> Vec<OpenPort> {
    use netstat2::{AddressFamilyFlags, ProtocolFlags, ProtocolSocketInfo, TcpState, get_sockets_info};
    let all = get_sockets_info(AddressFamilyFlags::IPV4 | AddressFamilyFlags::IPV6, ProtocolFlags::TCP | ProtocolFlags::UDP).unwrap_or_default();
    let mut out: Vec<OpenPort> = all
        .into_iter()
        .filter(|s| s.associated_pids.contains(&pid))
        .filter_map(|s| match s.protocol_socket_info {
            ProtocolSocketInfo::Tcp(t) if t.state == TcpState::Listen => Some(OpenPort { proto: "TCP", address: t.local_addr, port: t.local_port }),
            ProtocolSocketInfo::Tcp(_) => None,
            ProtocolSocketInfo::Udp(u) => Some(OpenPort { proto: "UDP", address: u.local_addr, port: u.local_port }),
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

// ---------------------------------------------------------------------------
// Pare-feu Windows : une règle précise par serveur (ce java.exe, ce port TCP, réseaux PRIVÉS, sous-réseau local)
// ---------------------------------------------------------------------------
fn rule_name(id: &str) -> Result<String> {
    let ok = id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    if ok { Ok(format!("LocalChunk-{id}")) } else { Err(Error::technical("id invalide")) }
}

pub async fn rule_exists(id: &str) -> bool {
    if !cfg!(windows) {
        return true;
    }
    let Ok(name) = rule_name(id) else { return false };
    // Le code de retour de netsh ne dépend pas de la langue de Windows.
    let r = command(system32().join("netsh.exe")).args(["advfirewall", "firewall", "show", "rule", &format!("name={name}")]).output().await;
    r.is_ok_and(|o| o.status.success())
}

/// PowerShell ferme aussi une chaîne avec les apostrophes typographiques (« O’Brien ») : toutes sont doublées.
fn quote(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            out.push(c);
        }
    }
    out + "'"
}

/// Script exécuté avec l'accord administrateur (fenêtre Windows). Encodé : aucun problème de guillemets.
async fn run_elevated(inner: &str) -> Result<()> {
    use base64::Engine;
    let utf16: Vec<u8> = inner.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let b64 = base64::engine::general_purpose::STANDARD.encode(utf16);
    let ps = system32().join("WindowsPowerShell\\v1.0\\powershell.exe");
    let outer = format!(
        "try {{ $p = Start-Process -FilePath {} -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{b64}'; exit $p.ExitCode }} catch {{ exit 1223 }}",
        quote(&ps.to_string_lossy())
    );
    match powershell(&outer, Duration::from_secs(120)).await.map(|(c, _)| c) {
        Some(0) => Ok(()),
        Some(1223) | None => bail!("La règle de pare-feu n'a pas été créée : la demande Windows (administrateur) a été refusée."; "Relance et clique « Oui » dans la fenêtre Windows, ou passe le serveur en mode « Ce PC uniquement »."),
        Some(c) => bail!("Windows n'a pas pu modifier le pare-feu (code {0}).", c; "Réessaie ; si ça recommence, passe le serveur en mode « Ce PC uniquement »."),
    }
}

fn firewall_script(name: &str, port: u16, java: &str) -> String {
    let netsh = quote(&system32().join("netsh.exe").to_string_lossy());
    let n = quote(&format!("name={name}"));
    format!(
        "& {netsh} advfirewall firewall delete rule {n} | Out-Null\n& {netsh} advfirewall firewall add rule {n} dir=in action=allow {} protocol=TCP localport={port} remoteip=localsubnet profile=private enable=yes | Out-Null\nexit $LASTEXITCODE",
        quote(&format!("program={java}"))
    )
}

pub async fn allow_in_firewall(id: &str, port: u16, java: &Path, runtimes: &Path) -> Result<()> {
    let name = rule_name(id)?;
    let exe = java.to_string_lossy();
    if port < 1024 || !crate::fs_safe::is_inside(runtimes, java) || !exe.to_lowercase().ends_with("\\java.exe") || exe.contains(['"', '\'', '`', '$', '\r', '\n']) {
        return Err(Error::technical("règle de pare-feu invalide"));
    }
    run_elevated(&firewall_script(&name, port, &exe)).await?;
    if !rule_exists(id).await {
        bail!("La règle de pare-feu n'a pas été créée."; "Réessaie ; si ça recommence, passe le serveur en mode « Ce PC uniquement ».");
    }
    Ok(())
}

pub async fn remove_from_firewall(id: &str) -> Result<()> {
    if !cfg!(windows) || !rule_exists(id).await {
        return Ok(());
    }
    let n = quote(&format!("name={}", rule_name(id)?));
    run_elevated(&format!("& {} advfirewall firewall delete rule {n} | Out-Null\nexit $LASTEXITCODE", quote(&system32().join("netsh.exe").to_string_lossy()))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apostrophes_doublees() {
        assert_eq!(quote("a'b’c‘d"), "'a''b’’c‘‘d'");
        assert!(rule_name("x; calc").is_err() && rule_name(&"a".repeat(36)).is_ok());
    }

    #[test]
    fn pid_etranger_jamais_reconnu() {
        let d = std::env::temp_dir().join(format!("lc-pid-{}", crate::fs_safe::random_hex(4)));
        crate::fs_safe::write_atomic(&d.join(RUNTIME_DIR).join("pid"), b"1").unwrap();
        // Ce programme de test n'est pas un Java installé par l'application.
        assert!(!is_our_java(std::process::id(), &d, &d) && !is_our_java(0, &d, &d) && !is_our_java(u32::MAX, &d, &d));
        crate::fs_safe::remove_dir(&d).unwrap();
    }

    #[test]
    fn port_occupe_vu() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = l.local_addr().unwrap().port();
        assert!(!port_free(p));
        assert!(open_ports(std::process::id()).iter().any(|o| o.port == p && o.address.is_loopback()));
    }
}
