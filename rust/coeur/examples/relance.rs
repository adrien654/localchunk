//! Essai : installe un fichier de mise à jour à la place d'un autre, puis le relance.
//! Usage : relance <exécutable en place> <nouveau fichier>
use lc_coeur::download::{Algo, Hasher};
use lc_coeur::update::{File, Place, Ready};
fn main() {
    let a: Vec<std::path::PathBuf> = std::env::args().skip(1).map(Into::into).collect();
    let bytes = std::fs::read(&a[1]).expect("nouveau fichier");
    let mut h = Hasher::new(Algo::Sha512);
    h.update(&bytes);
    let info = File { name: "essai.AppImage".into(), sha512: h.hex(), size: bytes.len() as u64 };
    println!("{:?}", Ready { file: a[1].clone(), info, place: Place::AppImage(a[0].clone()) }.install());
}
