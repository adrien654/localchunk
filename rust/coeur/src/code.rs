//! Codes d'invitation, liens `localchunk://`, et preuves de connaissance du code.
//!
//! Le code « XXXX-XXXX » (40 bits) est étiré par Argon2id (64 Mo, 3 passes) : chaque essai hors ligne coûte
//! cher en mémoire, ce qui gêne aussi les cartes graphiques. Il donne deux clés indépendantes :
//!  - `rendezvous` : signe la fiche d'annuaire qui mène à l'hôte ;
//!  - `auth` : ne quitte jamais la machine, sert aux preuves HMAC.
use argon2::{Algorithm, Argon2, Params, Version};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// Sans caractères ambigus (pas de I, L, O, U). 32 symboles = 5 bits chacun.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SALT: &[u8] = b"localchunk/v2/kdf";

/// Code valide, déjà normalisé. Effacé de la mémoire quand il n'est plus utilisé, jamais affiché par erreur.
#[derive(Clone, PartialEq, Eq)]
pub struct Code(Zeroizing<String>);

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Code(…)")
    }
}

impl Code {
    pub fn generate() -> Self {
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).expect("générateur aléatoire du système indisponible");
        // 256 est un multiple de 32 : aucun symbole n'est favorisé.
        let s: String = raw.iter().map(|b| ALPHABET[(b & 31) as usize] as char).collect();
        Self(Zeroizing::new(format!("{}-{}", &s[..4], &s[4..])))
    }

    /// Saisie tolérante : minuscules, espaces, O→0, I/L→1.
    pub fn parse(input: &str) -> Option<Self> {
        if input.len() > 40 {
            return None;
        }
        let mut s = Zeroizing::new(String::with_capacity(9));
        for c in input.chars().filter(|c| !c.is_whitespace() && *c != '-') {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            if !c.is_ascii() || !ALPHABET.contains(&(c as u8)) || s.len() >= 9 {
                return None;
            }
            if s.len() == 4 {
                s.push('-');
            }
            s.push(c);
        }
        (s.len() == 9).then_some(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Lent exprès (environ 0,1 s et 64 Mo) : à appeler hors du fil de l'interface.
    pub fn derive(&self) -> Keys {
        let params = Params::new(64 * 1024, 3, 1, Some(64)).expect("réglages Argon2 constants");
        let mut out = Zeroizing::new([0u8; 64]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(self.0.as_bytes(), SALT, out.as_mut())
            .expect("tailles Argon2 constantes");
        let mut k = Keys { rendezvous: Zeroizing::new([0; 32]), auth: Zeroizing::new([0; 32]) };
        k.rendezvous.copy_from_slice(&out[..32]);
        k.auth.copy_from_slice(&out[32..]);
        k
    }
}

#[derive(Clone)]
pub struct Keys {
    pub rendezvous: Zeroizing<[u8; 32]>,
    pub auth: Zeroizing<[u8; 32]>,
}

#[derive(Clone, Copy)]
pub enum Role {
    Guest,
    Host,
}

/// Preuve liée au rôle, aux deux identités ET au secret de CETTE session chiffrée (`channel`) :
/// une preuve captée ou relayée ailleurs ne vaut rien.
pub fn proof(auth: &[u8; 32], role: Role, channel: &[u8; 32], host: &[u8; 32], guest: &[u8; 32]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(auth).expect("HMAC accepte toute taille de clé");
    m.update(match role {
        Role::Guest => b"localchunk/v2/guest",
        Role::Host => b"localchunk/v2/host\0",
    });
    m.update(channel);
    m.update(host);
    m.update(guest);
    m.finalize().into_bytes().into()
}

/// Comparaison à temps constant.
pub fn proof_ok(expected: &[u8; 32], got: &str) -> bool {
    parse_hex32(got).is_some_and(|g| bool::from(g.ct_eq(expected)))
}

/// Identité d'invité différente pour chaque hôte : stable pour lui (il peut bannir), mais deux hôtes ne
/// peuvent pas savoir que c'est le même PC.
pub fn guest_seed(seed: &[u8; 32], host: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(seed).expect("HMAC accepte toute taille de clé");
    m.update(b"localchunk/v2/guest-id");
    m.update(host);
    Zeroizing::new(m.finalize().into_bytes().into())
}

pub fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::with_capacity(b.len() * 2), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

pub fn parse_hex32(s: &str) -> Option<[u8; 32]> {
    let b = s.as_bytes();
    if b.len() != 64 {
        return None;
    }
    let nib = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = (nib(b[2 * i])? << 4) | nib(b[2 * i + 1])?;
    }
    Some(out)
}

/// « 1A2B…9F0C » : début et fin d'une identité, pour l'affichage.
pub fn short_key(key: &[u8; 32]) -> String {
    let h = hex(key).to_uppercase();
    format!("{}…{}", &h[..4], &h[60..])
}

/// Identité publique d'un hôte à partir de sa graine secrète.
pub fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    *iroh::SecretKey::from_bytes(seed).public().as_bytes()
}

/// Nom affichable : lettres, chiffres et ponctuation simple, 40 caractères au plus. Aucun caractère de
/// contrôle ni d'inversion du sens d'écriture.
pub fn clean_name(n: &str) -> Option<String> {
    let kept: String = n.chars().take(400).filter(|c| c.is_alphanumeric() || " _-'.!".contains(*c)).collect();
    let s: String = kept.trim().chars().take(40).collect();
    let s = s.trim_end();
    (!s.is_empty()).then(|| s.to_owned())
}

/// Invitation : lien complet (identité de l'hôte épinglée) ou code seul.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    pub host: Option<[u8; 32]>,
    pub code: Code,
    pub name: Option<String>,
}

impl Invite {
    pub fn parse(input: &str) -> Option<Self> {
        let t = input.trim();
        if t.len() > 400 {
            return None;
        }
        if let Some(code) = Code::parse(t) {
            return Some(Self { host: None, code, name: None });
        }
        let u = url::Url::parse(t).ok()?;
        if u.scheme() != "localchunk" {
            return None;
        }
        let place = u.host_str().unwrap_or_else(|| u.path().trim_start_matches('/'));
        if !place.eq_ignore_ascii_case("join") {
            return None;
        }
        let get = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
        let host = match get("s").filter(|s| !s.is_empty()) {
            // Identité présente mais illisible : lien refusé, jamais ramené à « code seul ».
            Some(s) => Some(parse_hex32(&s)?),
            None => None,
        };
        Some(Self { host, code: Code::parse(&get("c")?)?, name: get("n").and_then(|n| clean_name(&n)) })
    }

    pub fn link(&self) -> String {
        let mut q = url::form_urlencoded::Serializer::new(String::new());
        if let Some(h) = &self.host {
            q.append_pair("s", &hex(h));
        }
        q.append_pair("c", self.code.as_str());
        if let Some(n) = &self.name {
            q.append_pair("n", n);
        }
        format!("localchunk://join?{}", q.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saisie_tolerante_et_stricte() {
        assert_eq!(Code::parse(" ab12 cd34 ").unwrap().as_str(), "AB12-CD34");
        assert_eq!(Code::parse("oil0-1234").unwrap().as_str(), "0110-1234");
        for bad in ["", "AB12-CD3", "AB12-CD345", "AB12-CD3U", "AB12-CDé4", "AB12_CD34", &"A".repeat(5000)] {
            assert!(Code::parse(bad).is_none(), "{bad:.20}");
        }
    }

    #[test]
    fn codes_varies_et_valides() {
        let all: std::collections::HashSet<String> = (0..2000).map(|_| Code::generate().as_str().to_owned()).collect();
        assert_eq!(all.len(), 2000);
        assert!(all.iter().all(|c| Code::parse(c).unwrap().as_str() == c));
    }

    #[test]
    fn code_jamais_dans_les_journaux() {
        let i = Invite::parse("AB12-CD34").unwrap();
        assert!(!format!("{i:?}").contains("AB12"));
    }

    #[test]
    fn derivation_stable_et_cles_distinctes() {
        let a = Code::parse("AB12-CD34").unwrap().derive();
        let b = Code::parse("ab12cd34").unwrap().derive();
        let c = Code::parse("AB12-CD35").unwrap().derive();
        assert_eq!(*a.auth, *b.auth);
        assert_ne!(*a.auth, *a.rendezvous);
        assert_ne!(*a.auth, *c.auth);
    }

    #[test]
    fn preuve_liee_au_role_a_la_session_et_aux_identites() {
        let (k, ch, h, g) = ([1; 32], [2; 32], [3; 32], [4; 32]);
        let p = proof(&k, Role::Guest, &ch, &h, &g);
        assert!(proof_ok(&p, &hex(&p)));
        for other in [
            proof(&k, Role::Host, &ch, &h, &g),
            proof(&k, Role::Guest, &[9; 32], &h, &g),
            proof(&k, Role::Guest, &ch, &g, &h),
            proof(&[9; 32], Role::Guest, &ch, &h, &g),
        ] {
            assert!(!proof_ok(&p, &hex(&other)));
        }
        assert!(!proof_ok(&p, "") && !proof_ok(&p, &"é".repeat(32)));
    }

    #[test]
    fn liens() {
        let i = Invite { host: Some([0xab; 32]), code: Code::parse("AB12-CD34").unwrap(), name: Some("L'île d'Été".into()) };
        assert_eq!(Invite::parse(&i.link()).unwrap(), i);
        // Même forme de lien que les versions 1.x.
        let old = format!("localchunk://join?s={}&c=AB12-CD34&n=Test+1", "ab".repeat(32));
        assert_eq!(Invite::parse(&old).unwrap().name.as_deref(), Some("Test 1"));
        for bad in ["https://join?c=AB12-CD34", "localchunk://autre?c=AB12-CD34", "localchunk://join?s=zz&c=AB12-CD34", "localchunk://join?c=", "localchunk://join"] {
            assert!(Invite::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn noms_nettoyes() {
        assert_eq!(clean_name("  Été<script>\u{202e}\n!  ").unwrap(), "Étéscript!");
        assert_eq!(clean_name(&"a".repeat(90)).unwrap().len(), 40);
        assert!(clean_name("\u{200b}<>").is_none());
    }
}
