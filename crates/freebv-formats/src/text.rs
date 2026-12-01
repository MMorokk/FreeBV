//! Helpers shared by the text-based parsers.

use crate::{Error, Format};

/// Converts file bytes to text. Valid UTF-8 is used as is; anything else is
/// read as Latin-1 so that every byte maps to a character and no line is lost.
pub fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Trimmed, non-empty lines with 1-based line numbers, for `\n`, `\r\n` and
/// bare `\r` endings.
pub fn numbered_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        // `str::lines` handles \n and \r\n; split leftover bare \r too.
        for part in raw.split('\r') {
            let t = part.trim();
            if !t.is_empty() {
                out.push((i + 1, t));
            }
        }
    }
    out
}

/// Whitespace-separated fields of one line, with typed accessors that report
/// the line number on error.
pub struct Fields<'a> {
    format: Format,
    line: usize,
    it: std::str::SplitWhitespace<'a>,
}

impl<'a> Fields<'a> {
    pub fn new(format: Format, line: usize, text: &'a str) -> Self {
        Fields {
            format,
            line,
            it: text.split_whitespace(),
        }
    }

    pub fn err(&self, message: impl Into<String>) -> Error {
        Error::Parse {
            format: self.format,
            line: self.line,
            message: message.into(),
        }
    }

    pub fn opt_str(&mut self) -> Option<&'a str> {
        self.it.next()
    }

    pub fn str(&mut self, what: &str) -> Result<&'a str, Error> {
        self.it
            .next()
            .ok_or_else(|| self.err(format!("missing {what}")))
    }

    pub fn int(&mut self, what: &str) -> Result<i64, Error> {
        let s = self.str(what)?;
        parse_int(s).ok_or_else(|| self.err(format!("{what}: expected an integer, got {s:?}")))
    }

    pub fn uint(&mut self, what: &str) -> Result<u32, Error> {
        let v = self.int(what)?;
        u32::try_from(v)
            .map_err(|_| self.err(format!("{what}: expected a positive number, got {v}")))
    }
}

/// Parses an integer, accepting a trailing fraction (`12.0`) as some
/// exporters write integers that way.
pub fn parse_int(s: &str) -> Option<i64> {
    s.parse::<i64>().ok().or_else(|| {
        let f = s.parse::<f64>().ok()?;
        (f.fract() == 0.0 && f.is_finite()).then_some(f as i64)
    })
}

/// Parses a float, accepting a comma as the decimal separator.
pub fn parse_float(s: &str) -> Option<f64> {
    s.parse::<f64>()
        .ok()
        .or_else(|| s.replace(',', ".").parse::<f64>().ok())
        .filter(|f| f.is_finite())
}

/// True if `needle` occurs in `haystack`.
pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_fallback() {
        assert_eq!(decode_text(b"R\xb5F"), "R\u{b5}F");
        assert_eq!(decode_text("µF".as_bytes()), "µF");
    }

    #[test]
    fn line_endings() {
        let v = numbered_lines("a\r\nb\rc\n\n d ");
        assert_eq!(v, vec![(1, "a"), (2, "b"), (2, "c"), (4, "d")]);
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_int("-99"), Some(-99));
        assert_eq!(parse_int("12.0"), Some(12));
        assert_eq!(parse_int("1.5"), None);
        assert_eq!(parse_float("1,25"), Some(1.25));
        assert_eq!(parse_float("nan"), None);
    }
}
