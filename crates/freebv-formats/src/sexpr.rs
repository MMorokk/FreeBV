//! A small S-expression reader for KiCad board files.
//!
//! Atoms and quoted strings both become [`Sx::Atom`]; KiCad does not care
//! about the difference when reading values.

/// One S-expression node.
#[derive(Debug, Clone, PartialEq)]
pub enum Sx {
    Atom(String),
    List(Vec<Sx>),
}

/// Maximum list nesting. Real boards stay far below this; the limit keeps a
/// damaged file from overflowing the stack.
const MAX_DEPTH: usize = 200;

impl Sx {
    /// The first atom of a list, such as `pad` in `(pad "1" smd ...)`.
    pub fn head(&self) -> Option<&str> {
        match self {
            Sx::List(v) => v.first().and_then(Sx::atom),
            Sx::Atom(_) => None,
        }
    }

    pub fn atom(&self) -> Option<&str> {
        match self {
            Sx::Atom(s) => Some(s),
            Sx::List(_) => None,
        }
    }

    /// Items of a list, including the head. Empty for atoms.
    pub fn items(&self) -> &[Sx] {
        match self {
            Sx::List(v) => v,
            Sx::Atom(_) => &[],
        }
    }

    /// Child lists whose head is `name`.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sx> + 'a {
        self.items().iter().filter(move |c| c.head() == Some(name))
    }

    /// First child list whose head is `name`.
    pub fn find(&self, name: &str) -> Option<&Sx> {
        self.items().iter().find(|c| c.head() == Some(name))
    }

    /// The atom at position `i` (0 is the head).
    pub fn str_at(&self, i: usize) -> Option<&str> {
        self.items().get(i).and_then(Sx::atom)
    }

    /// The number at position `i` (0 is the head).
    pub fn num_at(&self, i: usize) -> Option<f64> {
        self.str_at(i)?
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
    }

    /// True if a bare atom `flag` appears among the items, as in
    /// `(fp_text value "x" hide)`.
    pub fn has_flag(&self, flag: &str) -> bool {
        self.items().iter().any(|c| c.atom() == Some(flag))
    }

    /// Numbers of the child list `name`, as in `(size 1 2)`.
    pub fn nums(&self, name: &str) -> Vec<f64> {
        self.find(name)
            .map(|c| {
                c.items()[1..]
                    .iter()
                    .filter_map(|a| a.atom()?.parse::<f64>().ok())
                    .filter(|f| f.is_finite())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Parses one S-expression from `text`. Text after it is ignored.
pub fn parse(text: &str) -> Result<Sx, String> {
    let bytes = text.as_bytes();
    let mut stack: Vec<Vec<Sx>> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b'(' => {
                if stack.len() >= MAX_DEPTH {
                    return Err("nesting too deep".into());
                }
                stack.push(Vec::new());
                i += 1;
            }
            b')' => {
                let list = stack.pop().ok_or("unbalanced ')'")?;
                i += 1;
                match stack.last_mut() {
                    Some(parent) => parent.push(Sx::List(list)),
                    None => return Ok(Sx::List(list)),
                }
            }
            b'"' => {
                let mut s = Vec::new();
                i += 1;
                loop {
                    match bytes.get(i) {
                        None => return Err("unterminated string".into()),
                        Some(b'"') => {
                            i += 1;
                            break;
                        }
                        Some(b'\\') => {
                            match bytes.get(i + 1) {
                                Some(b'n') => s.push(b'\n'),
                                Some(b't') => s.push(b'\t'),
                                Some(&e) => s.push(e),
                                None => return Err("unterminated string".into()),
                            }
                            i += 2;
                        }
                        Some(&b) => {
                            s.push(b);
                            i += 1;
                        }
                    }
                }
                let atom = Sx::Atom(String::from_utf8_lossy(&s).into_owned());
                stack.last_mut().ok_or("text outside a list")?.push(atom);
            }
            c if c.is_ascii_whitespace() => i += 1,
            _ => {
                let start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'(' | b')' | b'"')
                {
                    i += 1;
                }
                let atom = Sx::Atom(text[start..i].to_owned());
                stack.last_mut().ok_or("text outside a list")?.push(atom);
            }
        }
    }
    Err("unexpected end of file".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lists_atoms_and_strings() {
        let sx = parse(r#"(pad "1" smd (at 1.5 -2) (net 3 "/A \"B\"")) trailing"#).unwrap();
        assert_eq!(sx.head(), Some("pad"));
        assert_eq!(sx.str_at(1), Some("1"));
        assert_eq!(sx.nums("at"), vec![1.5, -2.0]);
        assert_eq!(sx.find("net").unwrap().str_at(2), Some("/A \"B\""));
        assert!(sx.has_flag("smd"));
        assert!(parse("(a (b)").is_err());
        assert!(parse(")").is_err());
    }
}
