//! Messages d'accueil échangés une seule fois, sur le premier flux d'une connexion : taille (2 octets) puis JSON.
use iroh::endpoint::{RecvStream, SendStream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;

pub const ALPN: &[u8] = b"localchunk/2";
pub const VERSION: u32 = 2;
const MAX_FRAME: usize = 2048;

/// Raisons de fermeture, lues par l'autre côté.
pub mod close {
    pub const LEAVE: u32 = 0;
    pub const DENIED: u32 = 1;
    pub const KICKED: u32 = 2;
    pub const STOPPED: u32 = 3;
    pub const BUSY: u32 = 4;
    pub const REPLACED: u32 = 5;
}

#[derive(Serialize, Deserialize)]
pub struct Hello {
    pub v: u32,
    pub proof: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Reply {
    Welcome { proof: String, name: String },
    Deny { reason: Deny },
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Deny {
    Code,
    Version,
}

pub async fn send(tx: &mut SendStream, msg: &impl Serialize) -> std::io::Result<()> {
    let body = serde_json::to_vec(msg)?;
    let len = u16::try_from(body.len()).ok().filter(|n| usize::from(*n) <= MAX_FRAME).ok_or_else(|| std::io::Error::other("message trop long"))?;
    let mut out = Vec::with_capacity(body.len() + 2);
    out.extend(len.to_be_bytes());
    out.extend(body);
    tx.write_all(&out).await.map_err(std::io::Error::other)
}

/// Rien n'est réservé en mémoire avant d'avoir vérifié la taille annoncée.
pub async fn recv<T: DeserializeOwned>(rx: &mut RecvStream, limit: Duration) -> std::io::Result<T> {
    let read = async {
        let mut len = [0u8; 2];
        rx.read_exact(&mut len).await.map_err(std::io::Error::other)?;
        let len = usize::from(u16::from_be_bytes(len));
        if len > MAX_FRAME {
            return Err(std::io::Error::other("message trop long"));
        }
        let mut body = vec![0u8; len];
        rx.read_exact(&mut body).await.map_err(std::io::Error::other)?;
        Ok(serde_json::from_slice(&body)?)
    };
    tokio::time::timeout(limit, read).await.map_err(|_| std::io::Error::other("délai dépassé"))?
}
