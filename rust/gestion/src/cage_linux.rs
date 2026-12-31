#![cfg(target_os = "linux")]
use crate::cage::Cage;
use std::ffi::CString;
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const EXECUTE: u64 = 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
const READ: u64 = EXECUTE | READ_FILE | READ_DIR;
const ALL_V1: u64 = (1 << 13) - 1;
const REFER: u64 = 1 << 13;
const TRUNCATE: u64 = 1 << 14;
const IOCTL_DEV: u64 = 1 << 15;
const SPECIAL: u64 = 1 << 6 | 1 << 9 | 1 << 10 | 1 << 11;
const ON_FILE: u64 = EXECUTE | READ_FILE | 1 << 1 | TRUNCATE | IOCTL_DEV;
const RULE_PATH: libc::c_int = 1;

#[repr(C)]
struct Ruleset {
    fs: u64,
    net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct Rule {
    allowed: u64,
    parent: i32,
}

fn check(r: i64) -> Result<i64> {
    if r < 0 { Err(Error::last_os_error()) } else { Ok(r) }
}

fn allow(rules: &OwnedFd, path: &Path, rights: u64) -> Result<()> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    let fd = unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 { return if Error::last_os_error().kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(Error::other(format!("ouverture {} : {}", path.display(), Error::last_os_error()))) }; }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let rights = if path.is_dir() { rights } else { rights & ON_FILE };
    let rule = Rule { allowed: rights, parent: fd.as_raw_fd() };
    check(unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), RULE_PATH, &raw const rule, 0usize) }).map_err(|e| Error::new(e.kind(), format!("{} : {e}", path.display())))?;
    Ok(())
}

fn landlock(cage: &Cage) -> Result<OwnedFd> {
    let abi = check(unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, 0usize, 0usize, 1usize) }).map_err(|e| Error::new(e.kind(), format!("version : {e}")))?;
    let fs = ALL_V1 | if abi >= 2 { REFER } else { 0 } | if abi >= 3 { TRUNCATE } else { 0 } | if abi >= 5 { IOCTL_DEV } else { 0 };
    let set = Ruleset { fs, net: 0, scoped: if abi >= 6 { 3 } else { 0 } };
    let size = if abi >= 6 { 24 } else if abi >= 4 { 16 } else { 8 };
    let fd = check(unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &raw const set, size as usize, 0usize) }).map_err(|e| Error::new(e.kind(), format!("landlock : {e}")))?;
    let rules = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    allow(&rules, &cage.dir, fs & !SPECIAL)?;
    for p in &cage.read { allow(&rules, p, READ)?; }
    for p in ["/usr", "/bin", "/lib", "/lib64", "/lib32", "/etc/ld.so.cache", "/etc/ssl", "/etc/ca-certificates", "/etc/pki", "/etc/hosts", "/etc/host.conf", "/etc/resolv.conf", "/etc/nsswitch.conf", "/etc/gai.conf", "/etc/services", "/etc/protocols", "/etc/localtime", "/etc/timezone", "/etc/fonts", "/run/systemd/resolve", "/proc", "/sys/devices/system/cpu", "/sys/fs/cgroup", "/sys/kernel/mm"] {
        allow(&rules, Path::new(p), READ)?;
    }
    for p in ["/dev/null", "/dev/zero", "/dev/full", "/dev/random", "/dev/urandom"] { allow(&rules, Path::new(p), fs & ON_FILE & !EXECUTE)?; }
    Ok(rules)
}

const ARCH: u32 = if cfg!(target_arch = "x86_64") { 0xc000_003e } else { 0xc000_00b7 };
const DENIED: &[libc::c_long] = &[
    libc::SYS_ptrace, libc::SYS_process_vm_readv, libc::SYS_process_vm_writev, libc::SYS_pidfd_getfd, libc::SYS_io_uring_setup, libc::SYS_keyctl, libc::SYS_add_key, libc::SYS_request_key, libc::SYS_mount, libc::SYS_umount2, libc::SYS_unshare, libc::SYS_setns, libc::SYS_bpf, libc::SYS_perf_event_open,
    libc::SYS_userfaultfd, libc::SYS_open_by_handle_at, libc::SYS_kexec_load, libc::SYS_init_module, libc::SYS_finit_module, libc::SYS_delete_module, libc::SYS_pivot_root, libc::SYS_chroot, libc::SYS_personality,
];

fn op(code: u32, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter { code: code as u16, jt, jf, k }
}

fn filter(children: bool) -> Vec<libc::sock_filter> {
    const LOAD: u32 = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    const EQUAL: u32 = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    const OVER: u32 = libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K;
    const END: u32 = libc::BPF_RET | libc::BPF_K;
    let no = |e: i32| op(END, 0, 0, libc::SECCOMP_RET_ERRNO | e as u32);
    let mut f = vec![op(LOAD, 0, 0, 4), op(EQUAL, 1, 0, ARCH), op(END, 0, 0, libc::SECCOMP_RET_KILL_PROCESS), op(LOAD, 0, 0, 0)];
    if cfg!(target_arch = "x86_64") { f.extend([op(OVER, 0, 1, 0x4000_0000), no(libc::ENOSYS)]); }
    for s in DENIED { f.extend([op(EQUAL, 0, 1, *s as u32), no(libc::EPERM)]); }
    if !children {
        #[cfg(target_arch = "x86_64")]
        for s in [libc::SYS_fork, libc::SYS_vfork] { f.extend([op(EQUAL, 0, 1, s as u32), no(libc::EPERM)]); }
        f.extend([op(EQUAL, 0, 1, libc::SYS_clone3 as u32), no(libc::ENOSYS)]);
        f.extend([op(EQUAL, 0, 4, libc::SYS_clone as u32), op(LOAD, 0, 0, 16), op(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, 1, 0, libc::CLONE_THREAD as u32), no(libc::EPERM), op(END, 0, 0, libc::SECCOMP_RET_ALLOW)]);
    }
    f.extend([op(EQUAL, 0, 5, libc::SYS_socket as u32), op(LOAD, 0, 0, 16), op(EQUAL, 3, 0, libc::AF_INET as u32), op(EQUAL, 2, 0, libc::AF_INET6 as u32), op(EQUAL, 1, 0, libc::AF_NETLINK as u32), no(libc::EAFNOSUPPORT)]);
    f.push(op(END, 0, 0, libc::SECCOMP_RET_ALLOW));
    f
}

pub fn secure(cage: &Cage) -> Result<()> {
    landlock(cage).map(|_| ())
}

pub fn confine(cage: &Cage, c: &mut tokio::process::Command) -> Result<()> {
    let rules = landlock(cage)?;
    let code = filter(cage.children);
    let hook = move || {
        let program = libc::sock_fprog { len: code.len() as u16, filter: code.as_ptr().cast_mut() };
        let steps = unsafe {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::setsid() != -1
                && libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0usize) == 0
                && libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &raw const program, 0, 0) == 0
        };
        if steps { Ok(()) } else { Err(Error::last_os_error()) }
    };
    unsafe { c.pre_exec(hook) };
    c.env_clear().envs(cage.environment(&cage.dir)).env("PATH", "/usr/bin:/bin");
    Ok(())
}
