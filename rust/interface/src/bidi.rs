//! Phrases en arabe. GPUI place les mots d'une phrase mélangée (arabe et latin) dans le mauvais ordre et coupe
//! les lignes à l'envers. Ici, chaque mot est placé à part, de droite à gauche, et passe à la ligne tout seul.
//! Les passages en lettres latines (« LocalChunk Client », adresses, nombres) gardent leur sens.

/// Morceau de phrase, dans l'ordre de lecture.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Piece {
    /// Mot arabe, ponctuation comprise.
    Rtl(String),
    /// Passage de gauche à droite : ponctuation ouvrante, texte, ponctuation fermante. La ponctuation
    /// appartient à la phrase arabe, elle se place donc dans le sens de l'arabe.
    Ltr(String, String, String),
}

fn arabic(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

fn flush(out: &mut Vec<Piece>, run: &mut Vec<&str>) {
    // Un signe seul (« · ») en fin de passage latin sépare deux parties : il redevient un mot à part.
    let mut tail = vec![];
    while run.len() > 1 && run.last().is_some_and(|w| !w.chars().any(char::is_alphanumeric)) {
        tail.extend(run.pop());
    }
    if !run.is_empty() {
        let s = run.join(" ");
        let core = s.trim_start_matches(['(', '«', '[', '"']);
        let open = &s[..s.len() - core.len()];
        let text = core.trim_end_matches([')', '»', ']', '"', '.', ',', ':', ';', '!', '?', '،', '؟']);
        out.push(if text.is_empty() { Piece::Rtl(s.clone()) } else { Piece::Ltr(open.into(), text.into(), core[text.len()..].into()) });
        run.clear();
    }
    out.extend(tail.into_iter().rev().map(|w| Piece::Rtl(w.into())));
}

pub fn pieces(s: &str) -> Vec<Piece> {
    let (mut out, mut run) = (vec![], vec![]);
    for w in s.split_whitespace() {
        // La virgule et le point d'interrogation arabes n'en font pas un mot arabe : « LocalChunk Client، ».
        if w.chars().any(|c| arabic(c) && c.is_alphanumeric()) {
            flush(&mut out, &mut run);
            out.push(Piece::Rtl(w.into()));
        } else {
            run.push(w);
        }
    }
    flush(&mut out, &mut run);
    out
}

/// Marques invisibles : la ponctuation d'un mot arabe se place dans le sens de l'arabe (parenthèses comprises).
pub fn mark(s: &str) -> String {
    format!("\u{200f}{s}\u{200f}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(a: &str, b: &str, c: &str) -> Piece {
        Piece::Ltr(a.into(), b.into(), c.into())
    }
    fn r(a: &str) -> Piece {
        Piece::Rtl(a.into())
    }

    #[test]
    fn decoupage() {
        assert_eq!(pieces("أبقِ LocalChunk Client مفتوحًا."), [r("أبقِ"), l("", "LocalChunk Client", ""), r("مفتوحًا.")]);
        assert_eq!(pieces("(سيتم فصل Minecraft)."), [r("(سيتم"), r("فصل"), l("", "Minecraft", ").")]);
        assert_eq!(pieces("إصدار Paper 1.21.4 · اللاعبون 0/20"), [r("إصدار"), l("", "Paper 1.21.4", ""), r("·"), r("اللاعبون"), l("", "0/20", "")]);
        assert_eq!(pieces("A › B: 127.0.0.1:25566"), [l("", "A › B: 127.0.0.1:25566", "")]);
        assert_eq!(pieces("يثبّت LocalChunk Client، ويلصقون"), [r("يثبّت"), l("", "LocalChunk Client", "،"), r("ويلصقون")]);
        assert_eq!(pieces("« ? »"), [r("«"), r("?"), r("»")]);
        assert_eq!(pieces("  "), []);
    }

    #[test]
    fn rien_ne_se_perd() {
        for s in ["أ (B) ج، D! ه", "· · ·", "x", "«Serveur d'été» ؟"] {
            let all: String = pieces(s).iter().map(|p| match p { Piece::Rtl(a) => a.clone(), Piece::Ltr(a, b, c) => format!("{a}{b}{c}") }).collect();
            assert_eq!(all.replace(' ', ""), s.replace(' ', ""));
        }
    }
}
