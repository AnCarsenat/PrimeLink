//! Minimal HP PPL syntax highlighting for the editor (keywords, strings, comments, numbers).

use eframe::egui::{text::LayoutJob, Color32, FontId, TextFormat, Visuals};

const KEYWORDS: &[&str] = &[
    "BEGIN", "END", "IF", "THEN", "ELSE", "CASE", "DEFAULT", "FOR", "FROM", "TO", "STEP", "DOWNTO",
    "DO", "WHILE", "REPEAT", "UNTIL", "RETURN", "EXPORT", "LOCAL", "KILL", "BREAK", "CONTINUE",
    "IFERR", "AND", "OR", "NOT", "XOR", "MOD", "VIEW", "KEY", "CONST",
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Plain,
    Keyword,
    String,
    Comment,
    Number,
}

/// Split PPL source into highlighted spans. Pure, so it can be tested.
fn tokens(src: &str) -> Vec<(Kind, &str)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut plain = 0;
    fn flush<'a>(out: &mut Vec<(Kind, &'a str)>, src: &'a str, from: usize, to: usize) {
        if to > from {
            out.push((Kind::Plain, &src[from..to]));
        }
    }
    while i < b.len() {
        let c = b[i];
        let (kind, end) = if c == b'/' && b.get(i + 1) == Some(&b'/') {
            (
                Kind::Comment,
                src[i..].find('\n').map_or(b.len(), |n| i + n),
            )
        } else if c == b'"' {
            (
                Kind::String,
                src[i + 1..].find('"').map_or(b.len(), |n| i + n + 2),
            )
        } else if c.is_ascii_digit() && (i == 0 || !is_ident(b[i - 1])) {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                j += 1;
            }
            (Kind::Number, j)
        } else if is_ident(c) && (i == 0 || !is_ident(b[i - 1])) {
            let mut j = i;
            while j < b.len() && is_ident(b[j]) {
                j += 1;
            }
            let word = &src[i..j];
            if KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(word)) {
                (Kind::Keyword, j)
            } else {
                i = j;
                continue;
            }
        } else {
            // Advance one full UTF-8 character.
            i += src[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        flush(&mut out, src, plain, i);
        out.push((kind, &src[i..end]));
        i = end;
        plain = end;
    }
    flush(&mut out, src, plain, b.len());
    out
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

pub fn layout(src: &str, visuals: &Visuals, font: FontId, wrap_width: f32) -> LayoutJob {
    let dark = visuals.dark_mode;
    let color = |k: Kind| match (k, dark) {
        (Kind::Plain, _) => visuals.text_color(),
        (Kind::Keyword, true) => Color32::from_rgb(198, 120, 221),
        (Kind::Keyword, false) => Color32::from_rgb(150, 40, 170),
        (Kind::String, true) => Color32::from_rgb(152, 195, 121),
        (Kind::String, false) => Color32::from_rgb(40, 125, 40),
        (Kind::Comment, true) => Color32::from_gray(120),
        (Kind::Comment, false) => Color32::from_gray(130),
        (Kind::Number, true) => Color32::from_rgb(209, 154, 102),
        (Kind::Number, false) => Color32::from_rgb(170, 90, 0),
    };
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    for (k, text) in tokens(src) {
        let mut fmt = TextFormat::simple(font.clone(), color(k));
        fmt.italics = k == Kind::Comment;
        job.append(text, 0.0, fmt);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_cover_input_and_classify() {
        let src = "EXPORT F(x)\nBEGIN // hi\n  RETURN \"é\"+x2+3.5;\nEND;";
        let t = tokens(src);
        assert_eq!(t.iter().map(|(_, s)| *s).collect::<String>(), src);
        let kinds = |k: Kind| {
            t.iter()
                .filter(|(kk, _)| *kk == k)
                .map(|(_, s)| *s)
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(Kind::Keyword), ["EXPORT", "BEGIN", "RETURN", "END"]);
        assert_eq!(kinds(Kind::Comment), ["// hi"]);
        assert_eq!(kinds(Kind::String), ["\"é\""]);
        assert_eq!(kinds(Kind::Number), ["3.5"]); // "x2" is an identifier
    }

    #[test]
    fn unterminated_string_runs_to_end() {
        let t = tokens("A:=\"abc");
        assert_eq!(t.last().unwrap(), &(Kind::String, "\"abc"));
    }
}
