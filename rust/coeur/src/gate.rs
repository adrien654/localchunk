//! Filtre entre un invité et le serveur Minecraft : seul le protocole Minecraft passe, à un débit raisonnable.
//! L'invité ne choisit ni l'adresse ni le port (toujours 127.0.0.1:<port du serveur>).
use std::time::{Duration, Instant};

const MAX_HANDSHAKE: u32 = 1200;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Check {
    Ok,
    More,
    Bad,
}

/// Entier variable de Minecraft : (valeur, position suivante).
pub fn varint(b: &[u8], at: usize) -> Result<(u32, usize), Check> {
    let mut v = 0u32;
    for i in 0..5 {
        let x = *b.get(at + i).ok_or(Check::More)?;
        v |= u32::from(x & 0x7f).checked_shl(7 * i as u32).unwrap_or(0);
        if x & 0x80 == 0 {
            return Ok((v, at + i + 1));
        }
    }
    Err(Check::Bad)
}

/// Premier paquet d'une connexion Minecraft (« handshake », ou ancien ping 0xFE).
pub fn check_handshake(b: &[u8]) -> Check {
    if b.first() == Some(&0xfe) {
        return Check::Ok;
    }
    let (len, start) = match varint(b, 0) {
        Ok(v) => v,
        Err(e) => return e,
    };
    if !(5..=MAX_HANDSHAKE).contains(&len) {
        return Check::Bad;
    }
    let end = start + len as usize;
    if b.get(start).is_some_and(|id| *id != 0) {
        return Check::Bad;
    }
    let Some(p) = b.get(..end) else { return Check::More };
    let next = (|| {
        let (_, at) = varint(p, start + 1)?;
        let (host, at) = varint(p, at)?;
        // Longueur annoncée par l'invité : bornée avant toute addition.
        if host > MAX_HANDSHAKE {
            return Err(Check::Bad);
        }
        varint(p, at + host as usize + 2)
    })();
    match next {
        Ok((1..=3, at)) if at == end => Check::Ok,
        _ => Check::Bad,
    }
}

/// Débit partagé par toutes les connexions d'un même invité.
pub struct Bucket {
    tokens: f64,
    last: Instant,
    rate: f64,
    burst: f64,
}

impl Bucket {
    pub fn new(rate: u32, burst: u32) -> Self {
        Self { tokens: burst.into(), last: Instant::now(), rate: rate.into(), burst: burst.into() }
    }

    /// Attente avant de laisser passer n octets.
    pub fn take(&mut self, n: usize, now: Instant) -> Duration {
        let gained = now.saturating_duration_since(self.last).as_secs_f64() * self.rate;
        self.tokens = (self.tokens + gained).min(self.burst) - n as f64;
        self.last = now;
        if self.tokens >= 0.0 { Duration::ZERO } else { Duration::from_secs_f64(-self.tokens / self.rate) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn handshake(next: u8) -> Vec<u8> {
        let mut b = vec![0, 0xff, 0x05, 9];
        b.extend(b"localhost\x63\xdd");
        b.push(next);
        b.insert(0, b.len() as u8);
        b
    }

    #[test]
    fn accepte_minecraft_seulement() {
        for n in 1..=3 {
            assert_eq!(check_handshake(&handshake(n)), Check::Ok);
        }
        assert_eq!(check_handshake(&[0xfe, 1]), Check::Ok);
        assert_eq!(check_handshake(&handshake(4)), Check::Bad);
        assert_eq!(check_handshake(b"GET / HTTP/1.1\r\n\r\n"), Check::Bad);
        assert_eq!(check_handshake(b"SSH-2.0-OpenSSH"), Check::Bad);
        let h = handshake(2);
        for cut in 0..h.len() {
            assert_eq!(check_handshake(&h[..cut]), Check::More, "coupé à {cut}");
        }
    }

    #[test]
    fn octets_au_hasard_jamais_de_panique() {
        let mut b = [0u8; 48];
        for i in 0..200_000 {
            getrandom::fill(&mut b).unwrap();
            if i % 2 == 0 {
                b[0] = 5 + b[0] % 60;
                b[1] = 0;
            }
            let _ = check_handshake(&b[..i % 49]);
        }
        // Longueur d'adresse géante.
        assert_eq!(check_handshake(&[11, 0, 1, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0, 1, 1]), Check::Bad);
    }

    #[test]
    fn debit_limite() {
        let t = Instant::now();
        let mut b = Bucket::new(1000, 500);
        assert_eq!(b.take(500, t), Duration::ZERO);
        assert!(b.take(1000, t) >= Duration::from_millis(990));
        assert_eq!(b.take(1, t + Duration::from_secs(5)), Duration::ZERO);
    }
}
