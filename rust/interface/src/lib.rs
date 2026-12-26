//! Pièces d'interface communes au Client et au Serveur : champs, boutons, dialogues, éditeur, graphiques.
pub mod bidi;
pub mod chart;
pub mod editor;
pub mod i18n;
pub mod input;
pub mod instance;
pub mod widgets;

/// Langues de l'application qui appelle cette macro (fichiers `langues/*.json`).
#[macro_export]
macro_rules! langues {
    () => {
        lc_coeur::i18n::init([
            include_str!("../langues/fr.json"), include_str!("../langues/en.json"), include_str!("../langues/es.json"), include_str!("../langues/de.json"), include_str!("../langues/it.json"),
            include_str!("../langues/pl.json"), include_str!("../langues/ru.json"), include_str!("../langues/tr.json"), include_str!("../langues/zh.json"), include_str!("../langues/ja.json"),
            include_str!("../langues/ko.json"), include_str!("../langues/hi.json"), include_str!("../langues/ar.json"),
        ])
    };
}
