use crate::process::Proc;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;

const MOST: usize = 256;

pub fn free_inside(taken: u16) -> std::io::Result<u16> {
    for _ in 0..20 {
        let p = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port();
        if p != taken { return Ok(p); }
    }
    Err(std::io::ErrorKind::AddrInUse.into())
}

pub async fn open(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await
}

pub async fn serve(from: TcpListener, proc: Arc<Proc>, inside: u16) {
    let room = Arc::new(Semaphore::new(MOST));
    let mut links = tokio::task::JoinSet::new();
    let gone = proc.wait_exit();
    tokio::pin!(gone);
    loop {
        let mut s = tokio::select! {
            _ = &mut gone => return,
            Some(_) = links.join_next() => continue,
            s = from.accept() => match s { Ok((s, _)) => s, Err(_) => { tokio::time::sleep(Duration::from_millis(100)).await; continue; } },
        };
        let Ok(seat) = room.clone().try_acquire_owned() else { continue };
        let proc = proc.clone();
        links.spawn(async move {
            let _seat = seat;
            let Ok(Ok(to)) = tokio::task::spawn_blocking(move || proc.reach(inside)).await else { return };
            if to.set_nonblocking(true).is_err() { return; }
            let Ok(mut to) = TcpStream::from_std(to) else { return };
            let _ = (s.set_nodelay(true), to.set_nodelay(true));
            let _ = tokio::io::copy_bidirectional(&mut s, &mut to).await;
        });
    }
}
