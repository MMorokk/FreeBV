//! Searching the schematic text for part and net names.
//!
//! Names on the board and in the schematic rarely match exactly. Board
//! files can carry KiCad sheet paths (`/power/PP3V3`), the schematic can
//! add a suffix the board file lacks (`PP3V3_S5_REG` against `PP3V3_S5`) or
//! the other way round, and active-low marks differ (`/RESET`, `~RESET`).
//! [`search`] tries the name as given first, then a short list of variants,
//! and reports which one found something.

use crate::geom::PRect;
use crate::text::{split_tokens, TextIndex};

/// How a token has to match the query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MatchMode {
    /// The whole token equals the query.
    #[default]
    Whole,
    /// The token starts with the query.
    Prefix,
    /// The query appears anywhere in the token.
    Contains,
}

impl MatchMode {
    pub const ALL: [MatchMode; 3] = [MatchMode::Whole, MatchMode::Prefix, MatchMode::Contains];

    pub fn label(self) -> &'static str {
        match self {
            MatchMode::Whole => "Whole name",
            MatchMode::Prefix => "Starts with",
            MatchMode::Contains => "Contains",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchOptions {
    pub mode: MatchMode,
    pub case_sensitive: bool,
    /// Try trimmed and extended name variants when the name itself has no hits.
    pub variants: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            mode: MatchMode::Whole,
            case_sensitive: false,
            variants: true,
        }
    }
}

/// One match in the schematic.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub page: usize,
    /// Box of the matching characters.
    pub rect: PRect,
    /// The token that matched, as printed in the PDF.
    pub text: String,
}

/// Result of a search: the hits and the form of the name that found them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchResult {
    pub query: String,
    pub hits: Vec<SearchHit>,
    /// `Some` when the hits came from a variant rather than the name itself.
    pub variant: Option<String>,
}

/// Drops active-low and sheet-path marks at the start of a name.
/// Undoes KiCad's escapes in names (`MOSI{slash}SDA` is `MOSI/SDA` in the
/// schematic).
pub fn unescape(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('{') {
        return s.into();
    }
    let mut out = s.to_string();
    for (from, to) in [
        ("{slash}", "/"),
        ("{backslash}", "\\"),
        ("{space}", " "),
        ("{comma}", ","),
        ("{colon}", ":"),
        ("{dblquote}", "\""),
        ("{lt}", "<"),
        ("{gt}", ">"),
        ("{tab}", " "),
        ("{return}", " "),
        ("{brace}", "{"),
    ] {
        out = out.replace(from, to);
    }
    out.into()
}

pub fn strip_marks(s: &str) -> &str {
    s.trim().trim_start_matches(['/', '~', '!', '\\'])
}

fn fold(s: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        s.to_string()
    } else {
        s.to_uppercase()
    }
}

/// Variants of a name to try when it has no hits, most specific first.
/// Each variant is a [`Pattern`]: either a name to match the usual way, or a
/// name that must be followed by `_` and a suffix in the schematic.
pub fn variants(name: &str) -> Vec<Pattern> {
    let mut out: Vec<Pattern> = Vec::new();
    let mut add = |p: Pattern| {
        if !p.name.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    };
    let base = strip_marks(name);
    if base != name.trim() {
        add(Pattern::plain(base));
    }
    // KiCad sheet paths: `/sheet/NET` -> `NET`.
    let leaf = base.rsplit('/').next().unwrap_or(base);
    if leaf != base {
        add(Pattern::plain(leaf));
    }
    // The schematic adds a suffix: `PP3V3_S5` -> `PP3V3_S5_REG`.
    add(Pattern::suffixed(leaf));
    // The board adds a suffix: `PP3V3_S5_REG` -> `PP3V3_S5` -> `PP3V3`.
    let mut cut = leaf;
    while let Some(i) = cut.rfind('_') {
        cut = &cut[..i];
        if cut.chars().count() < 3 {
            break;
        }
        add(Pattern::plain(cut));
    }
    out
}

/// What to look for in each token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub name: String,
    /// Token must be `name` + `_` + something.
    pub suffixed: bool,
}

impl Pattern {
    pub fn plain(s: &str) -> Pattern {
        Pattern {
            name: s.to_string(),
            suffixed: false,
        }
    }

    pub fn suffixed(s: &str) -> Pattern {
        Pattern {
            name: s.to_string(),
            suffixed: true,
        }
    }

    pub fn label(&self) -> String {
        if self.suffixed {
            format!("{}_*", self.name)
        } else {
            self.name.clone()
        }
    }
}

/// Char range in `token` that matches, if it does.
pub fn match_token(
    token: &str,
    pat: &str,
    mode: MatchMode,
    suffixed: bool,
) -> Option<(usize, usize)> {
    if pat.is_empty() {
        return None;
    }
    let tok = strip_marks(token);
    let lead = token.chars().count() - tok.chars().count();
    let plen = pat.chars().count();
    if suffixed {
        let rest = tok.strip_prefix(pat)?;
        return (rest.len() > 1 && rest.starts_with('_'))
            .then(|| (lead, lead + tok.chars().count()));
    }
    match mode {
        MatchMode::Whole => (tok == pat).then_some((lead, lead + plen)),
        MatchMode::Prefix => tok.starts_with(pat).then_some((lead, lead + plen)),
        MatchMode::Contains => tok.find(pat).map(|b| {
            let s = lead + tok[..b].chars().count();
            (s, s + plen)
        }),
    }
}

fn run(index: &TextIndex, pat: &Pattern, opts: &SearchOptions) -> Vec<SearchHit> {
    let p = fold(&pat.name, opts.case_sensitive);
    let mut hits = Vec::new();
    for (pi, page) in index.pages.iter().enumerate() {
        for w in &page.words {
            let text = fold(&w.text, opts.case_sensitive);
            // Folding can change lengths for a few scripts; fall back to the
            // original text then, so char offsets stay valid.
            let text = if text.chars().count() == w.text.chars().count() {
                text
            } else {
                w.text.clone()
            };
            // A name with a separator in it (`MOSI/SDA`) is matched against
            // the whole word rather than its pieces.
            let tokens = if pat.name.chars().any(crate::text::is_separator) {
                let trimmed = text.trim_end_matches(['.', ',', ';', ':']);
                vec![crate::text::Token {
                    text: trimmed,
                    start: 0,
                    end: trimmed.chars().count(),
                }]
            } else {
                split_tokens(&text)
            };
            for t in tokens {
                if let Some((s, e)) = match_token(t.text, &p, opts.mode, pat.suffixed) {
                    let orig: String = w.text.chars().skip(t.start).take(t.end - t.start).collect();
                    hits.push(SearchHit {
                        page: pi,
                        rect: w.span_rect(t.start + s, t.start + e),
                        text: orig,
                    });
                }
            }
        }
    }
    hits
}

/// Searches every page for `query`, then its variants when allowed and the
/// query itself finds nothing.
pub fn search(index: &TextIndex, query: &str, opts: &SearchOptions) -> SearchResult {
    let query = unescape(query.trim());
    let query = query.as_ref();
    let mut res = SearchResult {
        query: query.to_string(),
        ..SearchResult::default()
    };
    if query.is_empty() {
        return res;
    }
    res.hits = run(index, &Pattern::plain(query), opts);
    if res.hits.is_empty() && opts.variants {
        for v in variants(query) {
            let hits = run(index, &v, opts);
            if !hits.is_empty() {
                res.hits = hits;
                res.variant = Some(v.label());
                break;
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::line;
    use crate::text::PageText;

    fn index(pages: &[&[&str]]) -> TextIndex {
        TextIndex {
            pages: pages
                .iter()
                .map(|lines| {
                    let mut chars = Vec::new();
                    for (i, l) in lines.iter().enumerate() {
                        chars.extend(line(l, 10.0, 10.0 + i as f32 * 20.0));
                    }
                    PageText::from_chars(chars)
                })
                .collect(),
        }
    }

    #[test]
    fn whole_name_and_case() {
        let ix = index(&[&["R12 R120 r12"], &["C1 R12/R13"]]);
        let r = search(&ix, "R12", &SearchOptions::default());
        assert_eq!(r.hits.len(), 3);
        assert_eq!(r.hits[2].page, 1);
        assert_eq!(r.hits[2].text, "R12");
        assert!(r.variant.is_none());
        let cs = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        assert_eq!(search(&ix, "R12", &cs).hits.len(), 2);
        let pre = SearchOptions {
            mode: MatchMode::Prefix,
            ..SearchOptions::default()
        };
        assert_eq!(search(&ix, "R12", &pre).hits.len(), 4);
    }

    #[test]
    fn contains_highlights_the_match_only() {
        let ix = index(&[&["XPP3V3X"]]);
        let o = SearchOptions {
            mode: MatchMode::Contains,
            ..SearchOptions::default()
        };
        let r = search(&ix, "PP3V3", &o);
        assert_eq!(r.hits.len(), 1);
        let w = &ix.pages[0].words[0];
        assert!(r.hits[0].rect.x0 > w.rect.x0 + 4.0);
        assert!(r.hits[0].rect.x1 < w.rect.x1 - 4.0);
    }

    #[test]
    fn variants_trim_and_extend() {
        let ix = index(&[&["PP3V3_S5 SDA", "/RESET PP1V8_S0_REG"]]);
        // Board has a suffix the schematic lacks.
        let r = search(&ix, "PP3V3_S5_REG", &SearchOptions::default());
        assert_eq!(r.variant.as_deref(), Some("PP3V3_S5"));
        assert_eq!(r.hits.len(), 1);
        // Schematic has a suffix the board lacks.
        let r = search(&ix, "PP1V8_S0", &SearchOptions::default());
        assert_eq!(r.variant.as_deref(), Some("PP1V8_S0_*"));
        assert_eq!(r.hits[0].text, "PP1V8_S0_REG");
        // KiCad sheet path on the board side.
        let r = search(&ix, "/sensors/SDA", &SearchOptions::default());
        assert_eq!(r.variant.as_deref(), Some("SDA"));
        // Active-low mark in the PDF.
        let r = search(&ix, "RESET", &SearchOptions::default());
        assert_eq!(r.hits.len(), 1);
        assert!(r.variant.is_none());
        // Variants off.
        let off = SearchOptions {
            variants: false,
            ..SearchOptions::default()
        };
        assert!(search(&ix, "PP3V3_S5_REG", &off).hits.is_empty());
    }

    #[test]
    fn names_with_separators_and_kicad_escapes() {
        let ix = index(&[&["MOSI/SDA SCLK"]]);
        let r = search(&ix, "MOSI{slash}SDA", &SearchOptions::default());
        assert_eq!(r.hits.len(), 1);
        assert!(r.variant.is_none());
        assert_eq!(r.hits[0].text, "MOSI/SDA");
        // The pieces still match on their own.
        assert_eq!(search(&ix, "SDA", &SearchOptions::default()).hits.len(), 1);
    }

    #[test]
    fn variant_list() {
        let v: Vec<String> = variants("/a/PP3V3_S5_REG")
            .iter()
            .map(|p| p.label())
            .collect();
        assert_eq!(
            v,
            [
                "a/PP3V3_S5_REG",
                "PP3V3_S5_REG",
                "PP3V3_S5_REG_*",
                "PP3V3_S5",
                "PP3V3"
            ]
        );
        // Never trims down to a stub.
        let v: Vec<String> = variants("U1_A").iter().map(|p| p.label()).collect();
        assert_eq!(v, ["U1_A_*"]);
    }
}
