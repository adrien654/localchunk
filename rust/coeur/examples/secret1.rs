//! Essai : un secret écrit par une vraie version 1.x est-il lisible ? Affiche sa forme, jamais sa valeur.
//! Usage : secret1 <dossier de données du Client 1.x>
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("dossier"));
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("client.json")).expect("client.json")).expect("JSON");
    let sealed = v["identity"].as_str().expect("identité");
    match lc_coeur::secret::open_v1(&dir, sealed) {
        Some(s) => println!("lisible : {} caractères hexadécimaux : {}", s.len(), s.iter().all(u8::is_ascii_hexdigit)),
        None => println!("illisible ({} caractères chiffrés)", sealed.len()),
    }
}
