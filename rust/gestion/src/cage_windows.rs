#![cfg(windows)]
use crate::cage::Cage;
use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Arc, OnceLock};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, FreeSid, CreateRestrictedToken, EqualSid, GetAce, GetSecurityDescriptorControl, ImpersonateLoggedOnUser, InitializeSecurityDescriptor, NO_INHERITANCE, RevertToSelf, SE_DACL_AUTO_INHERIT_REQ, SE_DACL_AUTO_INHERITED, SE_DACL_PROTECTED, SECURITY_DESCRIPTOR, SetFileSecurityW, SetSecurityDescriptorControl, SetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE, GetSecurityDescriptorDacl, GetTokenInformation, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES, SUB_CONTAINERS_AND_OBJECTS_INHERIT, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL, TOKEN_DUPLICATE, TOKEN_QUERY, TOKEN_USER, TokenDefaultDacl, TokenUser,
};
use windows_sys::Win32::Security::Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName};
use windows_sys::Win32::Storage::FileSystem::{DDD_EXACT_MATCH_ON_REMOVE, DDD_NO_BROADCAST_SYSTEM, DDD_REMOVE_DEFINITION, DefineDosDeviceW, GetLogicalDrives, QueryDosDeviceW};
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_PRIORITY_CLASS, JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject};
use windows_sys::Win32::System::StationsAndDesktops::CreateDesktopW;
use windows_sys::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, SE_GROUP_ENABLED, JOB_OBJECT_UILIMIT_ALL};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, DETACHED_PROCESS, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, INFINITE, NORMAL_PRIORITY_CLASS, InitializeProcThreadAttributeList, OpenProcessToken, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

const READ: u32 = 0x0012_00a9;
const NAMES: u32 = 0x0010_0081;
const PASSAGE: &str = "S-1-5-21-1279480643-1968727403-1666279784-1000";
const DEEP_PASSAGE: &str = "S-1-15-3-1024-1279480643-1968727403-1666279784-3021775421-1150832259-2716644017-905531184-1433907566";
const INTERNET: &str = "S-1-15-3-1";
const MODIFY: u32 = 0x0013_01bf;
const CHILD_PROCESS_RESTRICTED: u32 = 1;

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn check(ok: i32) -> Result<()> {
    if ok == 0 { Err(Error::last_os_error()) } else { Ok(()) }
}
fn status(code: u32) -> Result<()> {
    if code == 0 { Ok(()) } else { Err(Error::from_raw_os_error(code as i32)) }
}

struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

fn sid(text: &str) -> Result<Local> {
    let mut p = null_mut();
    check(unsafe { ConvertStringSidToSidW(wide(text).as_ptr(), &mut p) })?;
    Ok(Local(p))
}

fn descriptor(sddl: &str) -> Result<Local> {
    let mut p = null_mut();
    check(unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), SDDL_REVISION_1, &mut p, null_mut()) })?;
    Ok(Local(p))
}

fn grant(path: &Path, who: &Local, rights: u32) -> Result<()> {
    let name = wide(path);
    let (mut old, mut held): (*mut ACL, *mut c_void) = (null_mut(), null_mut());
    status(unsafe { GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut old, null_mut(), &mut held) })?;
    let _held = Local(held);
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        Trustee: TRUSTEE_W { TrusteeForm: TRUSTEE_IS_SID, ptstrName: who.0.cast(), ..unsafe { std::mem::zeroed() } },
    };
    let mut new: *mut ACL = null_mut();
    status(unsafe { SetEntriesInAclW(1, &entry, old, &mut new) })?;
    let new = Local(new.cast());
    status(unsafe { SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), new.0.cast(), null()) })
}

fn show_names(path: &Path, who: &Local) -> Result<()> {
    let name = wide(path);
    let (mut old, mut held): (*mut ACL, *mut c_void) = (null_mut(), null_mut());
    status(unsafe { GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut old, null_mut(), &mut held) })?;
    let held = Local(held);
    if old.is_null() { return Ok(()); }
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: NAMES,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W { TrusteeForm: TRUSTEE_IS_SID, ptstrName: who.0.cast(), ..unsafe { std::mem::zeroed() } },
    };
    let mut new: *mut ACL = null_mut();
    status(unsafe { SetEntriesInAclW(1, &entry, old, &mut new) })?;
    let new = Local(new.cast());
    let (mut control, mut revision) = (0, 0);
    check(unsafe { GetSecurityDescriptorControl(held.0, &mut control, &mut revision) })?;
    let keep = control & (SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED);
    let ask = if control & SE_DACL_AUTO_INHERITED != 0 { SE_DACL_AUTO_INHERIT_REQ } else { 0 };
    let mut d: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let at = (&raw mut d).cast();
    check(unsafe { InitializeSecurityDescriptor(at, 1) })?;
    check(unsafe { SetSecurityDescriptorDacl(at, 1, new.0.cast(), 0) })?;
    check(unsafe { SetSecurityDescriptorControl(at, SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED | SE_DACL_AUTO_INHERIT_REQ, keep | ask) })?;
    check(unsafe { SetFileSecurityW(name.as_ptr(), DACL_SECURITY_INFORMATION, at) })
}

fn sees_names(token: &OwnedHandle, path: &Path) -> Result<bool> {
    check(unsafe { ImpersonateLoggedOnUser(token.as_raw_handle()) })?;
    let seen = std::fs::read_dir(path).is_ok();
    if unsafe { RevertToSelf() } == 0 { std::process::abort(); }
    Ok(seen)
}

fn has(path: &Path, who: &Local, rights: u32) -> Result<bool> {
    let (mut acl, mut held): (*mut ACL, *mut c_void) = (null_mut(), null_mut());
    status(unsafe { GetNamedSecurityInfoW(wide(path).as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut acl, null_mut(), &mut held) })?;
    let _held = Local(held);
    if acl.is_null() { return Ok(true); }
    Ok((0..u32::from(unsafe { (*acl).AceCount })).any(|i| {
        let mut ace = null_mut();
        unsafe {
            if GetAce(acl, i, &mut ace) == 0 { return false; }
            let a = &*ace.cast::<ACCESS_ALLOWED_ACE>();
            u32::from(a.Header.AceType) == ACCESS_ALLOWED_ACE_TYPE && a.Mask & rights == rights && EqualSid((&raw const a.SidStart).cast_mut().cast(), who.0) != 0
        }
    }))
}

fn open_up(dir: &Path, own: &str) -> Result<()> {
    let who = sid(own)?;
    if !has(dir, &who, MODIFY)? { return grant(dir, &who, MODIFY); }
    let (mut files, mut todo) = (vec![], vec![dir.to_owned()]);
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d)? {
            let e = e?;
            let m = e.metadata()?;
            if crate::fs_safe::is_link(&m) { continue; }
            if !m.is_dir() { files.push(e.path()); continue; }
            if !has(&e.path(), &who, MODIFY)? { grant(&e.path(), &who, MODIFY)?; }
            todo.push(e.path());
        }
    }
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 8));
    let size = files.len().div_ceil(workers).max(1);
    std::thread::scope(|s| {
        let jobs: Vec<_> = files.chunks(size).map(|part| s.spawn(move || -> Result<()> {
            let who = sid(own)?;
            for f in part { if !has(f, &who, MODIFY)? { grant(f, &who, MODIFY)?; } }
            Ok(())
        })).collect();
        jobs.into_iter().try_for_each(|j| j.join().map_err(|_| Error::other("thread"))?)
    })
}

fn info(token: HANDLE, class: i32) -> Result<Vec<u64>> {
    let mut n = 0;
    unsafe { GetTokenInformation(token, class, null_mut(), 0, &mut n) };
    let mut b = vec![0u64; (n as usize).div_ceil(8).max(1)];
    check(unsafe { GetTokenInformation(token, class, b.as_mut_ptr().cast(), n, &mut n) })?;
    Ok(b)
}

fn text_of(who: *mut c_void) -> Result<String> {
    let mut text = null_mut();
    check(unsafe { ConvertSidToStringSidW(who, &mut text) })?;
    let text = Local(text.cast());
    let len = (0..200).take_while(|i| unsafe { *text.0.cast::<u16>().add(*i) } != 0).count();
    Ok(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text.0.cast::<u16>(), len) }))
}

fn deep_name(cage: &Cage) -> Result<String> {
    let name = profile(cage);
    let mut found = null_mut();
    let known = unsafe { CreateAppContainerProfile(name.as_ptr(), name.as_ptr(), name.as_ptr(), null(), 0, &mut found) };
    if known < 0 {
        let e = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut found) };
        if e < 0 || known as u32 != 0x8007_00b7 { return Err(Error::from_raw_os_error(known)); }
    }
    let text = text_of(found);
    unsafe { FreeSid(found) };
    text
}

fn secure_deep(cage: &Cage) -> Result<()> {
    let passage = sid(DEEP_PASSAGE)?;
    open_up(&cage.dir, &deep_name(cage)?)?;
    for p in cage.read.iter().filter(|p| p.exists()) { if !has(p, &passage, READ)? { grant(p, &passage, READ)?; } }
    Ok(())
}

pub struct Drive {
    letter: [u16; 3],
    target: Vec<u16>,
}

impl Drive {
    fn new(dir: &Path) -> Result<Self> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let target = wide(dir);
        let used = unsafe { GetLogicalDrives() };
        let same: Vec<u16> = "\\??\\".encode_utf16().chain(target.iter().copied()).collect();
        for i in (3..26u16).filter(|i| used >> i & 1 == 1) {
            let letter = [u16::from(b'A') + i, u16::from(b':'), 0];
            let mut known = vec![0u16; 4096];
            let n = unsafe { QueryDosDeviceW(letter.as_ptr(), known.as_mut_ptr(), 4096) };
            if n != 0 && known.starts_with(&same) { return Ok(Self { letter, target }); }
        }
        for i in (3..26u16).rev().filter(|i| used >> i & 1 == 0) {
            let letter = [u16::from(b'A') + i, u16::from(b':'), 0];
            let mut known = [0u16; 64];
            if unsafe { QueryDosDeviceW(letter.as_ptr(), known.as_mut_ptr(), 64) } != 0 || unsafe { GetLastError() } != ERROR_FILE_NOT_FOUND { continue; }
            check(unsafe { DefineDosDeviceW(DDD_NO_BROADCAST_SYSTEM, letter.as_ptr(), target.as_ptr()) })?;
            return Ok(Self { letter, target });
        }
        Err(Error::other("aucune lettre de lecteur libre"))
    }
    fn root(&self) -> std::path::PathBuf {
        format!("{}:\\", char::from(self.letter[0] as u8)).into()
    }
}

impl Drop for Drive {
    fn drop(&mut self) {
        unsafe { DefineDosDeviceW(DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE | DDD_NO_BROADCAST_SYSTEM, self.letter.as_ptr(), self.target.as_ptr()) };
    }
}

fn token(own: &Local, own_text: &str, deep: Option<&str>) -> Result<OwnedHandle> {
    let mut t: HANDLE = null_mut();
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT, &mut t) })?;
    let mine = unsafe { OwnedHandle::from_raw_handle(t) };
    let passage = sid(PASSAGE)?;
    let (world, users, restricted, admins) = (sid("S-1-1-0")?, sid("S-1-5-32-545")?, sid("S-1-5-12")?, sid("S-1-5-32-544")?);
    let only = [world.0, users.0, restricted.0, own.0, passage.0].map(|s| SID_AND_ATTRIBUTES { Sid: s, Attributes: 0 });
    let off = SID_AND_ATTRIBUTES { Sid: admins.0, Attributes: 0 };
    let mut new: HANDLE = null_mut();
    check(unsafe { CreateRestrictedToken(mine.as_raw_handle(), DISABLE_MAX_PRIVILEGE, 1, &off, 0, null(), if deep.is_some() { 0 } else { only.len() as u32 }, only.as_ptr(), &mut new) })?;
    let new = unsafe { OwnedHandle::from_raw_handle(new) };

    let user = info(t, TokenUser)?;
    let mut text = null_mut();
    check(unsafe { ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) })?;
    let text = Local(text.cast());
    let len = (0..200).take_while(|i| unsafe { *text.0.cast::<u16>().add(*i) } != 0).count();
    let user = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text.0.cast::<u16>(), len) });
    let d = descriptor(&format!("D:(A;;GA;;;SY)(A;;GA;;;{user})(A;;GA;;;{own_text}){}", deep.map_or_else(String::new, |d| format!("(A;;GA;;;{d})"))))?;
    let (mut there, mut acl, mut by_default) = (0, null_mut(), 0);
    check(unsafe { GetSecurityDescriptorDacl(d.0, &mut there, &mut acl, &mut by_default) })?;
    let default = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
    check(unsafe { SetTokenInformation(new.as_raw_handle(), TokenDefaultDacl, (&raw const default).cast(), size_of::<TOKEN_DEFAULT_DACL>() as u32) })?;
    Ok(new)
}

fn desktop() -> Result<&'static str> {
    static READY: OnceLock<bool> = OnceLock::new();
    let made = *READY.get_or_init(|| {
        let Ok(d) = descriptor("D:(A;;GA;;;WD)(A;;GA;;;RC)(A;;GA;;;AC)S:(ML;;NW;;;LW)") else { return false };
        let a = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: d.0, bInheritHandle: 0 };
        !unsafe { CreateDesktopW(wide("LocalChunkIsole").as_ptr(), null(), null(), 0, 0x01ff | 0x000f_0000, &a) }.is_null()
    });
    if made { Ok("winsta0\\LocalChunkIsole") } else { Err(Error::last_os_error()) }
}

fn quote(line: &mut Vec<u16>, arg: &OsStr) {
    let raw: Vec<u16> = arg.encode_wide().collect();
    let (q, b) = (u16::from(b'"'), u16::from(b'\\'));
    if !line.is_empty() { line.push(u16::from(b' ')); }
    line.push(q);
    let mut slashes = 0;
    for c in raw {
        if c == b {
            slashes += 1;
        } else {
            if c == q { line.extend(std::iter::repeat_n(b, slashes + 1)); }
            slashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(b, slashes));
    line.push(q);
}

struct Attributes(Vec<u64>);
impl Attributes {
    fn new(n: u32) -> Result<Self> {
        let mut size = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), n, 0, &mut size) };
        let mut b = vec![0u64; size.div_ceil(8)];
        check(unsafe { InitializeProcThreadAttributeList(b.as_mut_ptr().cast(), n, 0, &mut size) })?;
        Ok(Self(b))
    }
    fn set<T>(&mut self, what: u32, v: &T) -> Result<()> {
        check(unsafe { UpdateProcThreadAttribute(self.0.as_mut_ptr().cast(), 0, what as usize, (&raw const *v).cast(), size_of::<T>(), null_mut(), null()) })
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

struct Held {
    process: OwnedHandle,
    job: OwnedHandle,
    _drive: Option<Drive>,
}

pub struct Child {
    pub pid: u32,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
    pub door: Option<Door>,
    held: Arc<Held>,
}

impl Child {
    pub fn waiter(&self) -> impl FnOnce() -> Option<i32> + Send + use<> {
        let h = self.held.clone();
        move || {
            let mut code = 0;
            let ok = unsafe { WaitForSingleObject(h.process.as_raw_handle(), INFINITE) == WAIT_OBJECT_0 && GetExitCodeProcess(h.process.as_raw_handle(), &mut code) != 0 };
            unsafe { TerminateJobObject(h.job.as_raw_handle(), 1) };
            ok.then_some(code as i32)
        }
    }

    pub fn killer(&self) -> impl Fn() + Send + use<> {
        let h = self.held.clone();
        move || unsafe { TerminateProcess(h.process.as_raw_handle(), 1); }
    }
}

fn name(cage: &Cage) -> String {
    format!("S-1-5-21-{}-{}-{}-{}", cage.id[0], cage.id[1], cage.id[2], cage.id[3])
}

pub fn secure(cage: &Cage) -> Result<()> {
    let (own, restricted) = (sid(&name(cage))?, sid("S-1-5-12")?);
    open_up(&cage.dir, &name(cage))?;
    for p in cage.read.iter().filter(|p| p.exists()) { if !has(p, &restricted, READ)? { grant(p, &restricted, READ)?; } }
    if cage.deep {
        secure_deep(cage)?;
        return desktop().map(|_| ());
    }
    let (token, passage) = (token(&own, &name(cage), None)?, sid(PASSAGE)?);
    for parent in cage.dir.ancestors().skip(1).filter(|p| !p.as_os_str().is_empty()) {
        if !sees_names(&token, parent)? { let _ = show_names(parent, &passage); }
    }
    desktop().map(|_| ())
}

pub struct Door(OwnedHandle);

impl Door {
    fn new(process: &OwnedHandle) -> Result<Self> {
        let mut t: HANDLE = null_mut();
        check(unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_DUPLICATE | TOKEN_QUERY, &mut t) })?;
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(t) }))
    }
    pub fn reach(&self, port: u16) -> Result<std::net::TcpStream> {
        static READY: OnceLock<bool> = OnceLock::new();
        READY.get_or_init(|| std::net::TcpListener::bind("127.0.0.1:0").is_ok());
        check(unsafe { ImpersonateLoggedOnUser(self.0.as_raw_handle()) })?;
        let made = std::net::TcpStream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port).into(), std::time::Duration::from_secs(4));
        if unsafe { RevertToSelf() } == 0 { std::process::abort(); }
        made
    }
}

pub fn forget(cage: &Cage) {
    unsafe { DeleteAppContainerProfile(profile(cage).as_ptr()) };
}

fn profile(cage: &Cage) -> Vec<u16> {
    wide(profile_name(cage))
}

pub fn profile_name(cage: &Cage) -> String {
    format!("localchunk.{:08x}{:08x}{:08x}{:08x}", cage.id[0], cage.id[1], cage.id[2], cage.id[3])
}

pub fn spawn(cage: &Cage, program: &Path, args: &[String]) -> Result<Child> {
    let drive = if cage.deep { Some(Drive::new(&cage.dir)?) } else { None };
    let inside = drive.as_ref().map_or_else(|| cage.dir.clone(), Drive::root);
    let own_text = name(cage);
    let own = sid(&own_text)?;
    let deep = if cage.deep { Some(deep_name(cage)?) } else { None };
    let token = token(&own, &own_text, deep.as_deref())?;
    let mut place = wide(desktop()?);

    let ((in_r, in_w), (out_r, out_w), (err_r, err_w)) = (std::io::pipe()?, std::io::pipe()?, std::io::pipe()?);
    let theirs: [HANDLE; 3] = [in_r.as_raw_handle(), out_w.as_raw_handle(), err_w.as_raw_handle()];
    for h in theirs { check(unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })?; }

    let place_of = deep.as_deref().map(sid).transpose()?;
    let given = if cage.deep { [INTERNET, DEEP_PASSAGE].into_iter().map(sid).collect::<Result<Vec<_>>>()? } else { vec![] };
    let mut list: Vec<_> = given.iter().map(|g| SID_AND_ATTRIBUTES { Sid: g.0, Attributes: SE_GROUP_ENABLED as u32 }).collect();
    let lowbox = SECURITY_CAPABILITIES { AppContainerSid: place_of.as_ref().map_or(null_mut(), |p| p.0), Capabilities: list.as_mut_ptr(), CapabilityCount: list.len() as u32, Reserved: 0 };
    let mut attributes = Attributes::new(1 + u32::from(!cage.children) + u32::from(cage.deep))?;
    if cage.deep { attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &lowbox)?; }
    attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &theirs)?;
    if !cage.children { attributes.set(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &CHILD_PROCESS_RESTRICTED)?; }
    let mut start: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    start.StartupInfo.lpDesktop = place.as_mut_ptr();
    start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    [start.StartupInfo.hStdInput, start.StartupInfo.hStdOutput, start.StartupInfo.hStdError] = theirs;
    start.lpAttributeList = attributes.0.as_mut_ptr().cast();

    let mut line = vec![];
    quote(&mut line, program.as_os_str());
    for a in cage.jvm(&inside).iter().chain(args) { quote(&mut line, OsStr::new(a)); }
    line.push(0);
    let mut env = cage.environment(&inside);
    env.push(("PATH".into(), crate::system::system32().to_string_lossy().into_owned()));
    env.sort_by_key(|(k, _)| k.to_uppercase());
    let mut block: Vec<u16> = env.iter().flat_map(|(k, v)| wide(format!("{k}={v}"))).collect();
    block.push(0);

    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() { return Err(Error::last_os_error()); }
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS { UIRestrictionsClass: JOB_OBJECT_UILIMIT_ALL };
    check(unsafe { SetInformationJobObject(job.as_raw_handle(), JobObjectBasicUIRestrictions, (&raw const ui).cast(), size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32) })?;

    let mut most: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    most.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION | JOB_OBJECT_LIMIT_PRIORITY_CLASS;
    most.BasicLimitInformation.ActiveProcessLimit = if cage.children { 8 } else { 1 };
    most.BasicLimitInformation.PriorityClass = NORMAL_PRIORITY_CLASS;
    if let Some(mb) = cage.memory_mb {
        most.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
        most.JobMemoryLimit = usize::try_from(mb.saturating_mul(1 << 20)).unwrap_or(usize::MAX);
    }
    check(unsafe { SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const most).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) })?;

    let mut p: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS;
    check(unsafe { CreateProcessAsUserW(token.as_raw_handle(), wide(program).as_ptr(), line.as_mut_ptr(), null(), null(), 1, flags, block.as_ptr().cast(), wide(&inside).as_ptr(), (&raw const start).cast(), &mut p) })?;
    let (process, thread) = unsafe { (OwnedHandle::from_raw_handle(p.hProcess), OwnedHandle::from_raw_handle(p.hThread)) };
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) } == 0 || unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
        let e = Error::from_raw_os_error(unsafe { GetLastError() } as i32);
        unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        return Err(e);
    }
    let door = if cage.deep { Door::new(&process).ok() } else { None };
    let file = |h: OwnedHandle| Some(File::from(h));
    Ok(Child { pid: p.dwProcessId, stdin: file(in_w.into()), stdout: file(out_r.into()), stderr: file(err_r.into()), door, held: Arc::new(Held { process, job, _drive: drive }) })
}
