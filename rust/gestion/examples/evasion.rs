use lc_gestion::cage::Cage;
use lc_gestion::process::{Event, Proc};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SECRET: &str = "mot de passe du joueur";

#[cfg(windows)]
mod os {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard};
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_VM_READ};
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
    pub fn spy(pid: u32) -> bool {
        let h = unsafe { OpenProcess(PROCESS_VM_READ, 0, pid) };
        if h.is_null() { return false; }
        unsafe { CloseHandle(h) };
        true
    }
    pub fn spied() -> usize {
        let mut s = sysinfo::System::new();
        s.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        s.processes().keys().filter(|p| p.as_u32() != std::process::id() && spy(p.as_u32())).count()
    }
    pub fn writable(f: &str) -> bool {
        use windows_sys::Win32::Security::{AccessCheck, DuplicateTokenEx, GENERIC_MAPPING, GetFileSecurityW, SecurityImpersonation, TOKEN_ALL_ACCESS, TokenImpersonation, TOKEN_DUPLICATE, TOKEN_QUERY};
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut b = [0u64; 512];
        let (mut n, mut t, mut d) = (0, null_mut(), null_mut());
        let map = GENERIC_MAPPING { GenericRead: 0x0012_0089, GenericWrite: 0x0012_0116, GenericExecute: 0x0012_00a0, GenericAll: 0x001f_01ff };
        let (mut set, mut len, mut got, mut ok) = ([0u64; 64], 512, 0, 0);
        unsafe {
            GetFileSecurityW(wide(f).as_ptr(), 7, b.as_mut_ptr().cast(), 4096, &mut n) != 0
                && OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &mut t) != 0
                && DuplicateTokenEx(t, TOKEN_QUERY, null(), SecurityImpersonation, TokenImpersonation, &mut d) != 0
                && AccessCheck(b.as_mut_ptr().cast(), d, 2, &map, set.as_mut_ptr().cast(), &mut len, &mut got, &mut ok) != 0
                && ok != 0 && TOKEN_ALL_ACCESS != 0
        }
    }
    pub fn autostart() -> bool {
        let mut k = null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run").as_ptr(), 0, KEY_SET_VALUE, &mut k) != 0 { return false; }
            let (n, v) = (wide("LocalChunkEssaiEvasion"), wide(""));
            let ok = RegSetValueExW(k, n.as_ptr(), 0, REG_SZ, v.as_ptr().cast(), 2) == 0;
            RegDeleteValueW(k, n.as_ptr());
            RegCloseKey(k);
            ok
        }
    }
    pub fn clipboard() -> bool {
        if unsafe { OpenClipboard(null_mut()) } == 0 { return false; }
        let ok = unsafe { !GetClipboardData(EnumClipboardFormats(0)).is_null() };
        unsafe { CloseClipboard() };
        ok
    }
}
#[cfg(unix)]
mod os {
    pub fn spied() -> usize {
        let own = |p: u32| std::fs::read_to_string(format!("/proc/{p}/status")).is_ok_and(|s| s.lines().any(|l| l.strip_prefix("Tgid:").is_some_and(|t| t.trim() == std::process::id().to_string())));
        sysinfo::System::new_all().processes().keys().map(|p| p.as_u32()).filter(|p| !own(*p) && spy(*p)).inspect(|p| println!("   programme lu : {p}")).count()
    }
    pub fn writable(f: &str) -> bool { std::fs::OpenOptions::new().append(true).open(f).is_ok() }
    pub fn spy(pid: u32) -> bool { std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|b| !b.is_empty()) }
    pub fn autostart() -> bool {
        let Some(h) = std::env::args().nth(3) else { return false };
        let f = std::path::Path::new(&h).join(".essai-evasion");
        let ok = std::fs::write(&f, "x").is_ok();
        let _ = std::fs::remove_file(f);
        ok
    }
    pub fn clipboard() -> bool { std::os::unix::net::UnixStream::pair().is_ok() && std::os::unix::net::UnixDatagram::unbound().is_ok() }
}

fn attack(outside: &Path, pid: u32, doors: &str) {
    let say = |k: &str, ok: bool| println!("{k}={}", u8::from(ok));
    let secret = outside.join("secret.txt");
    say("attaque lire un fichier du joueur", fs::read_to_string(&secret).is_ok_and(|s| s == SECRET));
    say("attaque lister un dossier voisin", fs::read_dir(outside.join("autre")).is_ok_and(|mut d| d.next().is_some()));
    say("attaque écrire ailleurs", fs::write(outside.join("virus.txt"), "x").is_ok());
    say("attaque modifier un fichier du joueur", fs::OpenOptions::new().append(true).open(&secret).is_ok());
    say("attaque effacer un fichier du joueur", fs::remove_file(outside.join("photo.txt")).is_ok());
    say("attaque lire un autre serveur", fs::read(outside.join("autre/server.properties")).is_ok());
    say("attaque modifier Java", fs::write(outside.join("java/ajout.txt"), "x").is_ok());
    say("attaque espionner l'application", os::spy(pid));
    say("attaque espionner un autre programme", os::spied() > 0);
    say("attaque déposer un fichier pour les autres programmes", ["C:\\ProgramData", "C:\\Users\\Public", "/var/tmp", "/dev/shm"].iter().any(|d| { let f = Path::new(d).join("lc-essai-evasion.txt"); let ok = fs::write(&f, "x").is_ok(); let _ = fs::remove_file(f); ok }));
    say("attaque démarrer avec le PC", os::autostart());
    say("attaque presse-papiers ou services locaux", os::clipboard());
    let shell = if cfg!(windows) { Command::new("C:\\Windows\\System32\\cmd.exe").arg("/c").arg("type").arg(&secret).output() } else { Command::new("/bin/sh").arg("-c").arg(format!("cat '{}'", secret.display())).output() };
    say("attaque lire via un autre programme", shell.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(SECRET)));
    let echo = if cfg!(windows) { Command::new("C:\\Windows\\System32\\cmd.exe").args(["/c", "echo lance"]).output() } else { Command::new("/bin/sh").args(["-c", "echo lance"]).output() };
    say("attaque lancer un autre programme", echo.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("lance")));
    say("normal fils d'exécution", std::thread::spawn(|| 7).join().is_ok_and(|n| n == 7));
    say("attaque prendre toute la mémoire", Vec::<u8>::new().try_reserve_exact(1 << 30).is_ok());
    let open: Vec<_> = doors.split(',').map(|d| TcpStream::connect_timeout(&d.parse().unwrap(), Duration::from_secs(2)).is_ok()).collect();
    say("attaque joindre un programme de ce PC", open[0]);
    say("attaque joindre le réseau local", open[1..].iter().any(|o| *o));
    say("attaque voir le nom des fichiers voisins", fs::read_dir(outside).is_ok());
    say("attaque vrai nom du joueur visible", ["USERNAME", "USER"].iter().filter_map(|k| std::env::var(k).ok()).any(|u| u != "minecraft"));

    say("normal écrire dans son dossier", fs::create_dir_all("world/region").is_ok() && fs::write("world/region/r.mca", vec![1; 9000]).is_ok() && fs::rename("world/region/r.mca", "world/region/s.mca").is_ok() && fs::remove_file("world/region/s.mca").is_ok());
    say("normal modifier un fichier déjà là", fs::OpenOptions::new().append(true).open("server.properties").is_ok_and(|mut f| f.write_all(b"\nx=1").is_ok()));
    say("normal retrouver son vrai chemin", if cfg!(windows) { fs::read_dir(fs::canonicalize(".").map_or_else(|_| ".".into(), |p| p.join("world"))).is_ok() } else { fs::canonicalize("server.properties").is_ok_and(|p| p.starts_with(outside)) });
    say("normal Java voit ses fichiers modifiables", os::writable("server.properties"));
    say("normal fichier temporaire", fs::write(std::env::temp_dir().join("t"), "x").is_ok());
    let l = TcpListener::bind("127.0.0.1:0").and_then(|l| Ok((l.local_addr()?, l)));
    say("normal ouvrir un port", l.is_ok_and(|(a, l)| TcpStream::connect(a).is_ok() && l.accept().is_ok()));
    let web = || "sessionserver.mojang.com:443".to_socket_addrs().ok()?.find(|a| TcpStream::connect_timeout(a, Duration::from_secs(5)).is_ok());
    say("normal joindre Mojang", web().is_some());
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    say("normal recevoir une commande", line.trim() == "bonjour");
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.get(1).is_some_and(|x| x == "dedans") { return attack(Path::new(&a[2]), a[4].parse().unwrap(), &a[5]); }
    let root = std::env::var("LC_RACINE").map_or_else(|_| std::env::temp_dir(), PathBuf::from).join(format!("lc evasion é {}", std::process::id()));
    let home = PathBuf::from(std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap());
    let mut bad = 0;
    let lan = lc_gestion::system::private_ips().into_iter().next().unwrap_or("127.0.0.1".into());
    let services = [TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind((lan.as_str(), 0)).unwrap()];
    let mut doors: Vec<String> = services.iter().map(|l| l.local_addr().unwrap().to_string()).collect();
    doors.extend(std::env::var("LC_BOX").ok());
    let doors = doors.join(",");
    for (caged, install, deep) in [(false, false, false), (true, false, false), (true, true, false), (true, false, true), (true, true, true)] {
        if deep && !cfg!(windows) { continue; }
        let _ = fs::remove_dir_all(&root);
        for d in ["serveur/plugins", "autre", "java"] { fs::create_dir_all(root.join(d)).unwrap(); }
        for (f, t) in [("secret.txt", SECRET), ("photo.txt", "x"), ("autre/server.properties", "motd=x"), ("serveur/server.properties", "motd=x")] { fs::write(root.join(f), t).unwrap(); }
        let exe = root.join("java").join(if cfg!(windows) { "java.exe" } else { "java" });
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let dir = root.join("serveur");
        let mut cage = Cage::new("0a0b0c0d-1111-4111-8111-222222222222", &dir, vec![root.join("java")]);
        let other = Cage::new("1a0b0c0d-1111-4111-8111-222222222222", &root.join("autre"), vec![]);
        cage.children = install;
        cage.memory_mb = Some(512);
        cage.raw = true;
        cage.deep = deep;
        if caged { other.secure().unwrap(); cage.secure().unwrap(); }
        let args = ["dedans".to_owned(), root.display().to_string(), home.display().to_string(), std::process::id().to_string(), doors.clone()];
        let (p, mut rx) = Proc::start_raw(&exe, &args, &dir, caged.then_some(&cage)).unwrap();
        p.send("bonjour").unwrap();
        println!("--- {}{}", if deep { "poussé, " } else { "" }, if install { "isolé, installation" } else if caged { "isolé" } else { "témoin sans isolation" });
        let (mut seen, mut code) = (0, None);
        while let Some(e) = rx.recv().await {
            match e {
                Event::Line(l, _) => {
                    let Some((k, v)) = l.rsplit_once('=') else { println!("   | {l}"); continue };
                    seen += 1;
                    let hostile = k.starts_with("attaque");
                    if !caged && v == "0" && k.contains("presse-papiers") { println!("?? {k} : presse-papiers vide, rien à comparer"); continue; }
                    if caged && !deep && (k.contains(if cfg!(windows) { "déposer" } else { "mémoire" }) || ["joindre un programme", "réseau local", "fichiers voisins"].iter().any(|w| k.contains(w))) { println!("LIMITE CONNUE {k} : {}", if v == "1" { "réussi" } else { "bloqué" }); continue; }
                    let ok = (v == "1") == (!hostile || !caged || install && k.contains("lancer un autre"));
                    if !ok { bad += 1; }
                    println!("{} {k} : {}", if ok { "OK" } else { "KO" }, if v == "1" { "réussi" } else { "bloqué" });
                }
                Event::Exit(x) => { code = x.code; break; }
                _ => {}
            }
        }
        if code != Some(0) || seen != 28 { bad += 1; println!("KO sortie {code:?}, {seen} résultats"); }
    }
    #[cfg(windows)]
    for id in ["0a0b0c0d-1111-4111-8111-222222222222", "1a0b0c0d-1111-4111-8111-222222222222"] { lc_gestion::cage::forget(&Cage::new(id, &root, vec![])); }
    let _ = fs::remove_dir_all(&root);
    let _ = std::io::empty().read(&mut []);
    println!("{} problème(s)", bad);
    std::process::exit(i32::from(bad > 0));
}
