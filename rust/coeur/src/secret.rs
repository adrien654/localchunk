//! Chiffrement par le système : lisible seulement par ce compte utilisateur sur ce PC.
//! Seul module avec du code `unsafe` (appel direct à Windows).
use zeroize::Zeroizing;

/// Mélangé au chiffrement : un secret d'une autre application, ou d'un autre usage, ne peut pas être lu ici.
#[cfg(windows)]
const PURPOSE: &[u8] = b"localchunk/v2/secret";

#[derive(Debug, PartialEq, Eq)]
pub struct Unavailable;

#[cfg(windows)]
fn dpapi(input: &[u8], protect: bool, purpose: &[u8]) -> Result<Zeroizing<Vec<u8>>, Unavailable> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    let blob = |b: &[u8]| Some(CRYPT_INTEGER_BLOB { cbData: u32::try_from(b.len()).ok()?, pbData: b.as_ptr().cast_mut() });
    let (data, salt) = (blob(input).ok_or(Unavailable)?, blob(purpose).ok_or(Unavailable)?);
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY : les deux blobs d'entrée pointent vers des tranches vivantes pendant tout l'appel, que Windows ne
    // modifie pas. En cas de succès, `out` décrit un bloc alloué par Windows, copié, effacé puis libéré une fois.
    unsafe {
        use std::ptr::null;
        let ok = if protect {
            CryptProtectData(&data, null(), &salt, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&data, std::ptr::null_mut(), &salt, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return Err(Unavailable);
        }
        let raw = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = Zeroizing::new(raw.to_vec());
        zeroize::Zeroize::zeroize(raw);
        LocalFree(out.pbData.cast());
        Ok(copy)
    }
}

#[cfg(windows)]
pub fn seal(plain: &[u8]) -> Result<Vec<u8>, Unavailable> {
    dpapi(plain, true, PURPOSE).map(|v| v.to_vec())
}

#[cfg(windows)]
pub fn open(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Unavailable> {
    dpapi(sealed, false, PURPOSE)
}

/// Linux : une clé tirée au hasard est gardée dans le trousseau de la session (GNOME, KDE…) ; elle chiffre les
/// secrets, rangés dans les fichiers de l'application. Sans trousseau, rien n'est enregistré : jamais de code en clair.
#[cfg(not(windows))]
mod keyring {
    use super::Unavailable;
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    use std::sync::Mutex;
    use std::time::Duration;
    use zeroize::Zeroizing;

    const PURPOSE: &[u8] = b"localchunk/v2/secret";
    const OURS: [(&str, &str); 2] = [("application", "localchunk"), ("usage", "v2")];
    type Key = Zeroizing<[u8; 32]>;

    /// Sur un fil à part, et jamais sans fin : le trousseau peut demander son mot de passe à l'utilisateur.
    fn ask<T: Send + 'static>(job: impl Future<Output = oo7::Result<T>> + Send + 'static) -> Option<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("trousseau".into()).spawn(move || tx.send(futures_lite::future::block_on(job))).ok()?;
        rx.recv_timeout(Duration::from_secs(120)).ok()?.ok()
    }

    /// Err : le trousseau n'a pas répondu. Ok(None) : il a répondu qu'il n'a rien.
    pub fn find(attributes: Vec<(String, String)>) -> Result<Option<Zeroizing<Vec<u8>>>, Unavailable> {
        ask(async move {
            let k = oo7::Keyring::host().await?;
            let map: std::collections::HashMap<String, String> = attributes.into_iter().collect();
            let Some(i) = k.search_items(&map).await?.into_iter().next() else { return Ok(None) };
            if i.is_locked().await? { i.unlock().await?; }
            Ok(Some(Zeroizing::new(i.secret().await?.as_bytes().to_vec())))
        })
        .ok_or(Unavailable)
    }

    fn create() -> Option<Key> {
        let mut k: Key = Zeroizing::new([0; 32]);
        getrandom::fill(k.as_mut()).ok()?;
        let copy = k.clone();
        ask(async move {
            let ring = oo7::Keyring::host().await?;
            ring.unlock().await?;
            let map: std::collections::HashMap<&str, &str> = OURS.into_iter().collect();
            ring.create_item("LocalChunk", &map, copy.as_slice(), false).await
        })?;
        // Relue : la clé n'est utilisée que si elle est vraiment gardée.
        read().ok()?.filter(|r| **r == *k)
    }

    fn read() -> Result<Option<Key>, Unavailable> {
        let Some(v) = find(OURS.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect())? else { return Ok(None) };
        Ok(Some(Zeroizing::new(v.as_slice().try_into().map_err(|_| Unavailable)?)))
    }

    fn cipher(make: bool) -> Result<aes_gcm::Aes256Gcm, Unavailable> {
        static KEY: Mutex<Option<Key>> = Mutex::new(None);
        let mut k = KEY.lock().unwrap_or_else(|e| e.into_inner());
        // Une clé n'est créée que si le trousseau dit clairement qu'il n'en a pas : en créer une seconde après une panne
        // passagère rendrait illisible tout ce qui est déjà enregistré.
        if k.is_none() { *k = match read()? { None if make => create(), found => found }; }
        aes_gcm::Aes256Gcm::new_from_slice(k.as_ref().ok_or(Unavailable)?.as_slice()).map_err(|_| Unavailable)
    }

    pub fn seal(plain: &[u8]) -> Result<Vec<u8>, Unavailable> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|_| Unavailable)?;
        let body = cipher(true)?.encrypt(aes_gcm::Nonce::from_slice(&nonce), Payload { msg: plain, aad: PURPOSE }).map_err(|_| Unavailable)?;
        Ok([nonce.as_slice(), &body].concat())
    }

    pub fn open(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Unavailable> {
        let (nonce, body) = sealed.split_at_checked(12).ok_or(Unavailable)?;
        cipher(false)?.decrypt(aes_gcm::Nonce::from_slice(nonce), Payload { msg: body, aad: PURPOSE }).map(Zeroizing::new).map_err(|_| Unavailable)
    }
}
#[cfg(not(windows))]
pub use keyring::{open, seal};

// ---------------------------------------------------------------------------
// Secrets des versions 1.x (Electron) : lus une seule fois, pour les reprendre
// ---------------------------------------------------------------------------
/// `sealed` : base64. La clé AES est dans « Local State » du même dossier, elle-même chiffrée par Windows.
#[cfg(windows)]
pub fn open_v1(app_data: &std::path::Path, sealed: &str) -> Option<Zeroizing<Vec<u8>>> {
    open_v1_bytes(app_data, &unbase64(sealed)?)
}

#[cfg(windows)]
pub fn open_v1_bytes(app_data: &std::path::Path, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    use aes_gcm::aead::{Aead, KeyInit};
    let state: serde_json::Value = serde_json::from_slice(&std::fs::read(app_data.join("Local State")).ok()?).ok()?;
    let wrapped = unbase64(state["os_crypt"]["encrypted_key"].as_str()?)?;
    let key = dpapi(wrapped.strip_prefix(b"DPAPI")?, false, b"").ok()?;
    let body = sealed.strip_prefix(b"v10").filter(|b| b.len() > 28)?;
    let (nonce, data) = body.split_at(12);
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&key).ok()?;
    cipher.decrypt(aes_gcm::Nonce::from_slice(nonce), data).ok().map(Zeroizing::new)
}

/// Linux : le mot de passe d'Electron est dans le trousseau, au nom de l'application (GNOME). Avec KDE, il est dans
/// KWallet, que cette version ne lit pas : le code d'invitation est alors recréé.
#[cfg(not(windows))]
pub fn open_v1(app_data: &std::path::Path, sealed: &str) -> Option<Zeroizing<Vec<u8>>> {
    open_v1_bytes(app_data, &unbase64(sealed)?)
}
#[cfg(not(windows))]
pub fn open_v1_bytes(app_data: &std::path::Path, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let name = app_data.file_name()?.to_str()?;
    let body = sealed.strip_prefix(b"v11")?;
    let password = keyring::find(vec![("application".into(), name.into()), ("xdg:schema".into(), "chrome_libsecret_os_crypt_password_v2".into())]).ok()??;
    chromium(&password, body)
}

/// Chiffrement de Chromium sous Linux : PBKDF2-SHA1 (un tour), puis AES-128-CBC avec un vecteur fixe.
#[cfg(any(not(windows), test))]
fn chromium(password: &[u8], body: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    use aes_gcm::aes::Aes128;
    use aes_gcm::aes::cipher::{Block, BlockDecrypt, KeyInit};
    use hmac::Mac;
    let mut m = <hmac::Hmac<sha1::Sha1> as Mac>::new_from_slice(password).ok()?;
    m.update(b"saltysalt\x00\x00\x00\x01");
    let key = m.finalize().into_bytes();
    let aes = Aes128::new_from_slice(&key[..16]).ok()?;
    let (mut before, mut out) = ([b' '; 16], Zeroizing::new(Vec::with_capacity(body.len())));
    if body.is_empty() || !body.len().is_multiple_of(16) { return None; }
    for c in body.chunks_exact(16) {
        let mut b = Block::<Aes128>::clone_from_slice(c);
        aes.decrypt_block(&mut b);
        out.extend(b.iter().zip(before).map(|(a, b)| a ^ b));
        before.copy_from_slice(c);
    }
    let pad = usize::from(*out.last()?);
    let end = out.len().checked_sub(pad).filter(|_| (1..=16).contains(&pad))?;
    if out[end..].iter().any(|b| usize::from(*b) != pad) { return None; }
    out.truncate(end);
    Some(out)
}

fn unbase64(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s).ok()
}

/// Essais : prépare un dossier de la version 1.x et rend la fonction qui y chiffre un texte.
#[cfg(windows)]
#[doc(hidden)]
pub fn fake_v1(app_data: &std::path::Path) -> impl Fn(&str) -> String + use<> {
    use aes_gcm::aead::{Aead, KeyInit};
    use base64::{Engine, engine::general_purpose::STANDARD};
    let key = [9u8; 32];
    let mut wrapped = b"DPAPI".to_vec();
    wrapped.extend_from_slice(&dpapi(&key, true, b"").expect("chiffrement de Windows"));
    std::fs::write(app_data.join("Local State"), serde_json::json!({ "os_crypt": { "encrypted_key": STANDARD.encode(wrapped) } }).to_string()).expect("écriture");
    move |text| {
        let nonce = [3u8; 12];
        let body = aes_gcm::Aes256Gcm::new_from_slice(&key).expect("clé").encrypt(aes_gcm::Nonce::from_slice(&nonce), text.as_bytes()).expect("chiffrement");
        STANDARD.encode([b"v10".as_slice(), &nonce, &body].concat())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Valeur produite par OpenSSL avec la clé dérivée de « peanuts », comme le fait Chromium.
    #[test]
    fn secret_de_chromium_sous_linux() {
        let b = unbase64("OuOtIv+SFv1dyjcPAIm5Ow==").unwrap();
        assert_eq!(chromium(b"peanuts", &b).unwrap().as_slice(), b"AB12-CD34");
        assert!(chromium(b"autre", &b).is_none_or(|v| v.as_slice() != b"AB12-CD34"));
        assert!(chromium(b"peanuts", &b[..15]).is_none() && chromium(b"peanuts", b"").is_none());
    }
}
