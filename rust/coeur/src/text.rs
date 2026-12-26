//! Textes traduits et erreurs lisibles.
pub use crate::i18n::tf;

pub fn t(key: &str) -> String {
    crate::i18n::t(key).to_string()
}

/// `tr!("clé {0}", valeur)` : texte traduit, arguments de tout type affichable.
#[macro_export]
macro_rules! tr {
    ($k:literal) => { $crate::text::t($k) };
    ($k:literal, $($a:expr),+ $(,)?) => { $crate::text::tf($k, &[$(&($a).to_string()),+]) };
}

/// Erreur présentée à l'utilisateur : message clair, puis quoi faire. `definitive` : inutile de réessayer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    pub hint: String,
    pub definitive: bool,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn new(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { message: message.into(), hint: hint.into(), definitive: true }
    }

    /// Panne technique (disque, réseau) : le détail est montré, une nouvelle tentative peut réussir.
    pub fn technical(detail: impl std::fmt::Display) -> Self {
        Self { message: tr!("Une erreur inattendue est survenue."), hint: detail.to_string(), definitive: false }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::technical(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::technical(e)
    }
}
impl From<tokio::task::JoinError> for Error {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::technical(e)
    }
}

/// `bail!("message {0}", x; "conseil")`
#[macro_export]
macro_rules! bail {
    ($k:literal $(, $a:expr)*; $h:literal $(, $b:expr)* $(,)?) => {
        return Err($crate::text::Error::new($crate::tr!($k $(, $a)*), $crate::tr!($h $(, $b)*)))
    };
}
#[macro_export]
macro_rules! err {
    ($k:literal $(, $a:expr)*; $h:literal $(, $b:expr)* $(,)?) => {
        $crate::text::Error::new($crate::tr!($k $(, $a)*), $crate::tr!($h $(, $b)*))
    };
}
