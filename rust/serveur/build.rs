//! Icône et informations de version du fichier .exe (Windows).
fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let n = v.split('-').next().unwrap().replace('.', ",");
    let icon = std::env::current_dir().unwrap().join("icon.ico").display().to_string().replace('\\', "/");
    let rc = format!(
        "1 ICON \"{icon}\"\n1 VERSIONINFO\nFILEVERSION {n},0\nPRODUCTVERSION {n},0\nBEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n  BLOCK \"040904b0\"\n  BEGIN\n   VALUE \"FileDescription\", \"LocalChunk Serveur\"\n   VALUE \"ProductName\", \"LocalChunk Serveur\"\n   VALUE \"ProductVersion\", \"{v}\"\n   VALUE \"LegalCopyright\", \"Copyright (C) 2026 Adrien654, GPL-3.0-or-later\"\n  END\n END\n BLOCK \"VarFileInfo\"\n BEGIN\n  VALUE \"Translation\", 0x409, 1200\n END\nEND\n"
    );
    let file = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("serveur.rc");
    std::fs::write(&file, rc).unwrap();
    embed_resource::compile(&file, embed_resource::NONE).manifest_optional().unwrap();
}
