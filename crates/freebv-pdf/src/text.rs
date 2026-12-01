//! Text index: the words on each page with their boxes, built from the
//! per-character boxes pdfium reports.
//!
//! Schematics place most text as short labels (part names, net names,
//! values), so a "word" here is a run of non-space characters that sit
//! next to each other. Each word keeps the box of every character so a
//! search can highlight just the matching piece of a word like `R12/R13`.

use crate::geom::PRect;

/// One character as extracted from the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextChar {
    pub ch: char,
    /// Tight box around the glyph's ink.
    pub rect: PRect,
    /// Box from the font's advance and ascent, which touches its neighbours
    /// in a word even for narrow glyphs like `1`.
    pub loose: PRect,
    /// Text runs top to bottom or bottom to top (rotated 90 or 270 degrees).
    pub vertical: bool,
}

/// A run of adjacent non-space characters.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// Box of the whole word.
    pub rect: PRect,
    /// Box of each char in `text`, in order.
    pub chars: Vec<PRect>,
}

impl Word {
    /// Box covering chars `start..end` (char indices).
    pub fn span_rect(&self, start: usize, end: usize) -> PRect {
        let end = end.min(self.chars.len());
        let mut it = self.chars[start.min(end)..end].iter();
        match it.next() {
            Some(first) => it.fold(*first, |a, r| a.union(r)),
            None => self.rect,
        }
    }

    /// The sub-token (see [`split_tokens`]) under the point, if any.
    pub fn token_at(&self, x: f32, y: f32) -> Option<(String, PRect)> {
        let idx = self
            .chars
            .iter()
            .enumerate()
            .min_by(|a, b| {
                a.1.distance_to(x, y)
                    .partial_cmp(&b.1.distance_to(x, y))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)?;
        split_tokens(&self.text)
            .into_iter()
            .find(|t| idx >= t.start && idx < t.end)
            .map(|t| (t.text.to_string(), self.span_rect(t.start, t.end)))
            .or_else(|| Some((self.text.clone(), self.rect)))
    }
}

/// Words on one page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageText {
    pub words: Vec<Word>,
}

impl PageText {
    /// Groups characters (in content order) into words.
    pub fn from_chars(chars: impl IntoIterator<Item = TextChar>) -> PageText {
        let mut words = Vec::new();
        let mut cur: Option<Word> = None;
        let mut last: Option<TextChar> = None;
        for c in chars {
            let degenerate = c.rect.width() <= 0.0 && c.rect.height() <= 0.0;
            if c.ch.is_whitespace() || c.ch.is_control() || c.ch == '\u{fffe}' || degenerate {
                if let Some(w) = cur.take() {
                    words.push(w);
                }
                last = None;
                continue;
            }
            if let (Some(prev), Some(_)) = (last, cur.as_ref()) {
                if !adjacent(&prev, &c) {
                    words.push(cur.take().expect("checked"));
                }
            }
            match cur.as_mut() {
                Some(w) => {
                    w.text.push(c.ch);
                    w.rect = w.rect.union(&c.rect);
                    w.chars.push(c.rect);
                }
                None => {
                    cur = Some(Word {
                        text: c.ch.to_string(),
                        rect: c.rect,
                        chars: vec![c.rect],
                    })
                }
            }
            last = Some(c);
        }
        if let Some(w) = cur {
            words.push(w);
        }
        PageText { words }
    }

    /// The word nearest to a point, within `slack` points.
    pub fn word_at(&self, x: f32, y: f32, slack: f32) -> Option<&Word> {
        self.words
            .iter()
            .map(|w| (w, w.rect.distance_to(x, y)))
            .filter(|(_, d)| *d <= slack)
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(w, _)| w)
    }
}

/// Whether `b` continues the word that ended with `a`.
///
/// Along the text direction the loose (advance) boxes must touch; across it
/// the tight (ink) boxes must overlap, so a label stacked under another one
/// does not join it.
fn adjacent(a: &TextChar, b: &TextChar) -> bool {
    if a.vertical != b.vertical {
        return false;
    }
    // Font size proxy: the larger side of either loose box.
    let size = [a.loose, b.loose, a.rect, b.rect]
        .iter()
        .map(|r| r.width().max(r.height()))
        .fold(0.0f32, f32::max);
    let (lx, ly) = a.loose.gaps(&b.loose);
    let (tx, ty) = a.rect.gaps(&b.rect);
    if a.vertical {
        ly <= size * 0.25 && tx <= size * 0.15
    } else {
        lx <= size * 0.25 && ty <= size * 0.15
    }
}

/// Text of a whole document, one entry per page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextIndex {
    pub pages: Vec<PageText>,
}

impl TextIndex {
    pub fn word_count(&self) -> usize {
        self.pages.iter().map(|p| p.words.len()).sum()
    }
}

/// A piece of a word between separators, with char offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token<'a> {
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
}

/// Characters that separate names packed into one label, as in `R12/R13`,
/// `C5,C6` or `(U3)`. Underscore, dash, dot and plus stay in, because net
/// names use them (`PP3V3_S5`, `USB_D+`, `VCC-1.8`).
pub fn is_separator(c: char) -> bool {
    matches!(
        c,
        ',' | ';'
            | '/'
            | '\\'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '<'
            | '>'
            | '"'
            | '\''
            | ':'
            | '='
    )
}

/// Splits a word into tokens at separators. Trailing dots and commas are
/// dropped from each token (`R12.` at the end of a note).
pub fn split_tokens<'a>(word: &'a str) -> Vec<Token<'a>> {
    let mut out = Vec::new();
    let mut start: Option<(usize, usize)> = None; // (char idx, byte idx)
    let mut ci = 0usize;
    let push = |out: &mut Vec<Token<'a>>, s: (usize, usize), e: (usize, usize)| {
        let text = &word[s.1..e.1];
        let trimmed = text.trim_end_matches(['.', '-']);
        let dropped = text[trimmed.len()..].chars().count();
        if !trimmed.is_empty() {
            out.push(Token {
                text: trimmed,
                start: s.0,
                end: e.0 - dropped,
            });
        }
    };
    for (bi, c) in word.char_indices() {
        if is_separator(c) {
            if let Some(s) = start.take() {
                push(&mut out, s, (ci, bi));
            }
        } else if start.is_none() {
            start = Some((ci, bi));
        }
        ci += 1;
    }
    if let Some(s) = start {
        push(&mut out, s, (ci, word.len()));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Lays out `text` as 6 pt wide glyphs on one line from `x`.
    pub(crate) fn line(text: &str, x: f32, y: f32) -> Vec<TextChar> {
        text.chars()
            .enumerate()
            .map(|(i, ch)| {
                let x0 = x + i as f32 * 6.0;
                TextChar {
                    ch,
                    rect: if ch == ' ' {
                        PRect::new(x0, y, x0, y)
                    } else if ch == '1' {
                        // Narrow glyph: ink far from both neighbours.
                        PRect::new(x0 + 2.5, y, x0 + 3.5, y + 8.0)
                    } else {
                        PRect::new(x0 + 0.5, y, x0 + 5.5, y + 8.0)
                    },
                    loose: PRect::new(x0, y - 1.0, x0 + 6.0, y + 9.0),
                    vertical: false,
                }
            })
            .collect()
    }

    #[test]
    fn words_from_chars() {
        let mut chars = line("R12 100nF", 10.0, 10.0);
        // Same line, far away, no space char between.
        chars.extend(line("C3", 200.0, 10.0));
        // Next line.
        chars.extend(line("PP3V3_S5", 10.0, 30.0));
        let p = PageText::from_chars(chars);
        let texts: Vec<&str> = p.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["R12", "100nF", "C3", "PP3V3_S5"]);
        assert_eq!(p.words[0].chars.len(), 3);
        assert_eq!(p.word_at(12.0, 12.0, 2.0).unwrap().text, "R12");
        assert!(p.word_at(150.0, 12.0, 2.0).is_none());
    }

    #[test]
    fn stacked_labels_stay_apart() {
        // `R1` with `10K` right under it, no newline char between.
        let mut chars = line("R1", 10.0, 10.0);
        chars.extend(line("10K", 4.0, 19.5));
        let p = PageText::from_chars(chars);
        let texts: Vec<&str> = p.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["R1", "10K"]);
    }

    #[test]
    fn vertical_text_is_one_word() {
        // Rotated label: glyph boxes stacked downwards.
        let chars: Vec<TextChar> = "U7"
            .chars()
            .enumerate()
            .map(|(i, ch)| TextChar {
                ch,
                rect: PRect::new(50.0, 10.0 + i as f32 * 6.0, 58.0, 15.5 + i as f32 * 6.0),
                loose: PRect::new(49.0, 10.0 + i as f32 * 6.0, 59.0, 16.0 + i as f32 * 6.0),
                vertical: true,
            })
            .collect();
        let p = PageText::from_chars(chars);
        assert_eq!(p.words.len(), 1);
        assert_eq!(p.words[0].text, "U7");
    }

    #[test]
    fn tokens() {
        let t: Vec<&str> = split_tokens("R12/R13").iter().map(|t| t.text).collect();
        assert_eq!(t, ["R12", "R13"]);
        let t = split_tokens("(U3).");
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].text, t[0].start, t[0].end), ("U3", 1, 3));
        let t: Vec<&str> = split_tokens("USB_D+").iter().map(|t| t.text).collect();
        assert_eq!(t, ["USB_D+"]);
        assert!(split_tokens("//").is_empty());
    }

    #[test]
    fn token_under_pointer() {
        let p = PageText::from_chars(line("R12/R13", 0.0, 0.0));
        let w = &p.words[0];
        let (t, r) = w.token_at(30.0, 4.0).unwrap();
        assert_eq!(t, "R13");
        assert!(r.x0 > 20.0);
        assert_eq!(w.token_at(2.0, 4.0).unwrap().0, "R12");
    }
}
