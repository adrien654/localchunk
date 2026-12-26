//! Charge du PC et de chaque serveur, toutes les deux secondes, pendant cinq minutes.
use crate::manager::Manager;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::watch;

pub const EVERY: Duration = Duration::from_secs(2);
pub const KEEP: usize = 150;

#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// En % du PC entier.
    pub cpu: f32,
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    /// Moteur 3D le plus chargé, en %. None : mesure indisponible sur ce PC.
    pub gpu: Option<f32>,
    /// Par serveur allumé : % du PC entier, et mémoire réellement utilisée par Java.
    pub servers: HashMap<String, (f32, u64)>,
}

#[cfg(windows)]
use crate::windows::Gpu;
/// Linux : seules les cartes AMD donnent cette mesure sans outil en plus.
#[cfg(not(windows))]
struct Gpu(std::path::PathBuf);
#[cfg(not(windows))]
impl Gpu {
    fn open() -> Option<Self> {
        let cards = std::fs::read_dir("/sys/class/drm").ok()?.flatten().map(|e| e.path().join("device/gpu_busy_percent"));
        cards.into_iter().find(|p| p.is_file()).map(Self)
    }
    fn read(&mut self) -> Option<f32> {
        std::fs::read_to_string(&self.0).ok()?.trim().parse().ok()
    }
}

#[derive(Clone)]
pub struct Metrics {
    history: Arc<Mutex<VecDeque<Sample>>>,
    pub changed: watch::Receiver<()>,
    /// Mesures suspendues quand personne ne les regarde.
    pub visible: watch::Sender<bool>,
}

impl Metrics {
    pub fn start(m: Manager) -> Self {
        let (tx, changed) = watch::channel(());
        let (visible, mut seen) = watch::channel(true);
        let history = Arc::new(Mutex::new(VecDeque::new()));
        let h = history.clone();
        std::thread::Builder::new().name("mesures".into()).spawn(move || {
            let mut s = System::new();
            let mut gpu = Gpu::open();
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
            loop {
                if !*seen.borrow() && futures_util::FutureExt::now_or_never(seen.wait_for(|v| *v)).is_none() { std::thread::sleep(EVERY); continue; }
                s.refresh_cpu_usage();
                s.refresh_memory();
                let pids = m.pids();
                let list: Vec<Pid> = pids.iter().map(|(_, p)| Pid::from_u32(*p)).collect();
                s.refresh_processes_specifics(ProcessesToUpdate::Some(&list), true, ProcessRefreshKind::nothing().with_cpu().with_memory());
                let servers = pids.into_iter().filter_map(|(id, p)| { let p = s.process(Pid::from_u32(p))?; Some((id, (p.cpu_usage() / cores, p.memory() >> 20))) }).collect();
                let gpu = gpu.as_mut().and_then(Gpu::read);
                {
                    let mut h = h.lock().unwrap_or_else(|e| e.into_inner());
                    h.push_back(Sample { cpu: s.global_cpu_usage(), ram_used_mb: s.used_memory() >> 20, ram_total_mb: s.total_memory() >> 20, gpu, servers });
                    if h.len() > KEEP { h.pop_front(); }
                }
                if tx.send(()).is_err() { return; }
                std::thread::sleep(EVERY);
            }
        }).expect("fil des mesures");
        Self { history, changed, visible }
    }

    pub fn history(&self) -> Vec<Sample> {
        self.history.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
    }
}
