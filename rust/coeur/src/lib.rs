//! Cœur de LocalChunk : tout ce qui ne dépend pas de la fenêtre.
//!
//! Règle : rien ici ne bloque l'interface. Les calculs lents et le réseau tournent sur leurs propres fils.
pub mod code;
pub mod download;
pub mod fs_safe;
pub mod gate;
pub mod guest;
pub mod host;
pub mod i18n;
pub mod net;
pub mod presence;
#[allow(unsafe_code)]
pub mod secret;
pub mod store;
pub mod text;
pub mod update;
pub mod wire;

/// Erreur lisible : les deux textes sont des clés de traduction (français), traduites à l'affichage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserError {
    pub message: &'static str,
    pub hint: &'static str,
}

impl UserError {
    pub const fn new(message: &'static str, hint: &'static str) -> Self {
        Self { message, hint }
    }
}

impl std::fmt::Display for UserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for UserError {}
