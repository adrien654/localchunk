use crate::widgets::set_dark;
use gpui::{App, WindowAppearance};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Choice {
    #[default]
    System,
    Light,
    Dark,
}

impl Choice {
    pub const ALL: [(Self, &'static str); 3] = [(Self::System, "Comme le système"), (Self::Light, "Clair"), (Self::Dark, "Sombre")];

    pub fn label(self) -> &'static str {
        Self::ALL[self as usize].1
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()].0
    }

    fn word(self) -> &'static str {
        ["system", "light", "dark"][self as usize]
    }

    fn parse(s: &str) -> Self {
        Self::ALL.iter().map(|c| c.0).find(|c| c.word() == s.trim()).unwrap_or_default()
    }
}

pub struct Theme {
    file: PathBuf,
    pub choice: Choice,
}

impl Theme {
    pub fn load(data: &Path) -> Self {
        let file = data.join("theme.txt");
        let choice = std::fs::read_to_string(&file).map(|s| Choice::parse(&s)).unwrap_or_default();
        Self { file, choice }
    }

    pub fn set(&mut self, choice: Choice) -> std::io::Result<()> {
        self.choice = choice;
        if let Some(d) = self.file.parent() { std::fs::create_dir_all(d)?; }
        std::fs::write(&self.file, choice.word())
    }

    pub fn apply(&self, cx: &mut App) {
        set_dark(match self.choice {
            Choice::System => matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
            c => c == Choice::Dark,
        });
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choix_du_theme_garde() {
        let d = std::env::temp_dir().join(format!("lc-theme-{}", std::process::id()));
        assert_eq!(Theme::load(&d).choice, Choice::System);
        for (c, _) in Choice::ALL {
            Theme::load(&d).set(c).unwrap();
            assert_eq!(Theme::load(&d).choice, c);
        }
        std::fs::write(d.join("theme.txt"), "autre").unwrap();
        assert_eq!(Theme::load(&d).choice, Choice::System);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(Choice::System.next().next().next(), Choice::System);
    }
}
