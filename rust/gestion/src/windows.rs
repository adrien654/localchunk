//! Appels Windows directs : droits, mise en veille, fin de session, carte graphique.
#![cfg(windows)]
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use tokio::sync::Notify;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, TranslateMessage, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn elevated() -> bool {
    let (mut token, mut e, mut n) = (null_mut(), TOKEN_ELEVATION { TokenIsElevated: 0 }, 0u32);
    // SAFETY : pseudo-poignée du processus courant ; les tailles passées sont celles des variables locales.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return false; }
        let ok = GetTokenInformation(token, TokenElevation, (&raw mut e).cast::<c_void>(), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
        CloseHandle(token);
        ok != 0 && e.TokenIsElevated != 0
    }
}

/// Pas de mise en veille tant qu'un serveur tourne (l'écran peut s'éteindre). Le réglage suit le fil appelant : à
/// appeler toujours depuis le même.
pub fn keep_awake(on: bool) {
    // SAFETY : simple réglage, aucun pointeur.
    unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
}

// ---------------------------------------------------------------------------
// Arrêt de Windows : les mondes sont sauvegardés avant
// ---------------------------------------------------------------------------
static BUSY: AtomicBool = AtomicBool::new(false);
static REASON: OnceLock<Vec<u16>> = OnceLock::new();
static ENDING: Notify = Notify::const_new();

/// Serveurs allumés : Windows attendra leur arrêt.
pub fn hold_session(on: bool) {
    BUSY.store(on, SeqCst);
}

unsafe extern "system" fn session(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION if BUSY.load(SeqCst) => {
            if let Some(r) = REASON.get() {
                // SAFETY : fenêtre de ce fil, texte terminé par zéro et gardé pour toujours.
                unsafe { ShutdownBlockReasonCreate(h, r.as_ptr()) };
            }
            ENDING.notify_one();
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            // SAFETY : fenêtre de ce fil.
            unsafe { ShutdownBlockReasonDestroy(h) };
            0
        }
        // SAFETY : arguments transmis tels que reçus.
        _ => unsafe { DefWindowProcW(h, msg, w, l) },
    }
}

/// Rend la main quand Windows veut fermer la session alors que des serveurs tournent.
pub async fn session_end(reason: &str) {
    if REASON.set(wide(reason)).is_ok() {
        let _ = std::thread::Builder::new().name("session".into()).spawn(|| {
            let class = wide("LocalChunkSession");
            // SAFETY : fenêtre invisible créée et servie par ce fil ; les textes vivent jusqu'à la fin de la boucle.
            unsafe {
                let instance = GetModuleHandleW(std::ptr::null());
                let c = WNDCLASSW { lpfnWndProc: Some(session), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
                if RegisterClassW(&c) == 0 { return; }
                if CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, std::ptr::null()).is_null() { return; }
                let mut m = std::mem::zeroed();
                while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        });
    }
    ENDING.notified().await;
}

// ---------------------------------------------------------------------------
// Carte graphique
// ---------------------------------------------------------------------------
pub struct Gpu {
    query: *mut c_void,
    counter: *mut c_void,
}

impl Gpu {
    pub fn open() -> Option<Self> {
        let (mut query, mut counter) = (null_mut(), null_mut());
        let path = wide("\\GPU Engine(*)\\Utilization Percentage");
        // SAFETY : poignées locales, chemin terminé par zéro.
        unsafe {
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 { return None; }
            if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) != 0 || PdhCollectQueryData(query) != 0 {
                PdhCloseQuery(query);
                return None;
            }
        }
        Some(Self { query, counter })
    }

    /// Moteur 3D le plus chargé, en %, depuis l'appel précédent.
    pub fn read(&mut self) -> Option<f32> {
        let (mut size, mut count) = (0u32, 0u32);
        // SAFETY : premier appel pour connaître la taille, second avec un tampon de cette taille, aligné sur 8 octets.
        // Les noms pointent dans ce tampon et sont terminés par zéro.
        unsafe {
            if PdhCollectQueryData(self.query) != 0 { return None; }
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, null_mut()) != PDH_MORE_DATA { return None; }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 { return None; }
            let mut engines: HashMap<String, f64> = HashMap::new();
            for i in std::slice::from_raw_parts(items, count as usize) {
                let len = (0..512).take_while(|n| *i.szName.add(*n) != 0).count();
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(i.szName, len));
                // « pid_1234_luid_…_engtype_3D » : on additionne tous les programmes sur le même moteur.
                if let Some((_, engine)) = name.strip_prefix("pid_").and_then(|n| n.split_once('_')).filter(|(_, e)| e.ends_with("engtype_3D")) {
                    *engines.entry(engine.into()).or_default() += i.FmtValue.Anonymous.doubleValue;
                }
            }
            engines.into_values().reduce(f64::max).map(|v| v.clamp(0.0, 100.0) as f32)
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY : poignée ouverte par `open`, fermée une seule fois.
        unsafe { PdhCloseQuery(self.query) };
    }
}
