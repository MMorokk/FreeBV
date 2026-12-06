//! Notes: free text with `#tags` and photos, on a board item, the whole
//! board or a region of a PDF page.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{BlobId, Id, Meta, Record, Target};

/// Longest note text kept, in bytes. Longer text is cut (at a character
/// boundary) so a pasted file cannot bloat state or sync.
pub const MAX_NOTE_BYTES: usize = 64 * 1024;

/// Most tags kept on one note.
pub const MAX_TAGS: usize = 32;

/// Most bytes of extension data (as JSON) on one note.
pub const MAX_EXT_BYTES: usize = 16 * 1024;

/// Extension data could not be set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtError {
    /// Plugin ids and keys are non-empty and use only lower-case ASCII
    /// letters, digits, `_`, `-` and `.` (keys may also use `/`).
    BadKey,
    /// The note's extension data would pass [`MAX_EXT_BYTES`].
    TooBig,
}

/// The [`Note::ext`] key for `key` of plugin `plugin`:
/// `plugin:<plugin>/<key>`.
pub fn ext_key(plugin: &str, key: &str) -> Result<String, ExtError> {
    let ok = |s: &str, slash: bool| {
        !s.is_empty()
            && s.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b"_-.".contains(&b)
                    || (slash && b == b'/')
            })
    };
    if ok(plugin, false) && ok(key, true) {
        Ok(format!("plugin:{plugin}/{key}"))
    } else {
        Err(ExtError::BadKey)
    }
}

/// A photo attached to a note, stored as a blob.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Photo {
    pub blob: BlobId,
    /// The original file name, for display only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: Id,
    pub target: Target,
    /// Light markdown.
    pub text: String,
    /// Lower-case tags found in the text (`#reflowed` gives `reflowed`),
    /// kept in the record so search and servers need not parse text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub photos: Vec<Photo>,
    /// Data that extensions (plugins) keep on the note, under keys made by
    /// [`ext_key`]. Synced and packed with the note; readers that do not
    /// know a key keep it unchanged.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ext: BTreeMap<String, serde_json::Value>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl Note {
    /// A new note by the local user; text is trimmed and tags extracted.
    pub fn new(target: Target, text: &str) -> Note {
        let mut n = Note {
            id: Id::new(),
            target,
            text: String::new(),
            tags: Vec::new(),
            photos: Vec::new(),
            ext: BTreeMap::new(),
            meta: Meta::now(),
        };
        n.set_text_raw(text);
        n
    }

    /// Replaces the text (trimmed, tags re-extracted) and marks the edit.
    /// Returns false when nothing changed.
    pub fn set_text(&mut self, text: &str) -> bool {
        let before = self.text.clone();
        self.set_text_raw(text);
        if self.text == before {
            return false;
        }
        self.meta.touch();
        true
    }

    fn set_text_raw(&mut self, text: &str) {
        let mut t = text.trim();
        if t.len() > MAX_NOTE_BYTES {
            let mut end = MAX_NOTE_BYTES;
            while !t.is_char_boundary(end) {
                end -= 1;
            }
            t = &t[..end];
        }
        self.text = t.to_string();
        self.tags = extract_tags(&self.text);
    }

    /// Extension data of `plugin` under `key`.
    pub fn ext(&self, plugin: &str, key: &str) -> Option<&serde_json::Value> {
        self.ext.get(&ext_key(plugin, key).ok()?)
    }

    /// Sets (or with `None` removes) extension data and marks the edit.
    /// Returns false when nothing changed.
    pub fn set_ext(
        &mut self,
        plugin: &str,
        key: &str,
        value: Option<serde_json::Value>,
    ) -> Result<bool, ExtError> {
        let k = ext_key(plugin, key)?;
        if self.ext.get(&k) == value.as_ref() {
            return Ok(false);
        }
        let mut ext = self.ext.clone();
        match value {
            Some(v) => ext.insert(k, v),
            None => ext.remove(&k),
        };
        let size = serde_json::to_vec(&ext).map_or(usize::MAX, |v| v.len());
        if size > MAX_EXT_BYTES {
            return Err(ExtError::TooBig);
        }
        self.ext = ext;
        self.meta.touch();
        Ok(true)
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        let tag = tag.trim_start_matches('#');
        self.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
    }
}

impl Record for Note {
    fn id(&self) -> Id {
        self.id
    }
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

/// The `#tags` in `text`, lower case, first use first, no repeats. A tag
/// starts with `#` at the start of the text or after a space or
/// punctuation, then letters, digits, `_` or `-`; it must contain a
/// letter, so `#3` (a pin number) is not a tag.
pub fn extract_tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        let starts = c == '#' && prev.map_or(true, |p| p.is_whitespace() || "([{,;:".contains(p));
        prev = Some(c);
        if !starts {
            continue;
        }
        let rest = &text[i + 1..];
        let end = rest
            .char_indices()
            .find(|&(_, c)| !(c.is_alphanumeric() || c == '_' || c == '-'))
            .map_or(rest.len(), |(j, _)| j);
        let tag = rest[..end].trim_end_matches('-').to_lowercase();
        if !tag.is_empty()
            && tag.chars().count() <= 40
            && tag.chars().any(char::is_alphabetic)
            && !out.contains(&tag)
            && out.len() < MAX_TAGS
        {
            out.push(tag);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_data() {
        let mut n = Note::new(Target::Board, "hi");
        let plain = serde_json::to_string(&n).unwrap();
        assert!(
            !plain.contains("\"ext\""),
            "empty ext is not written: {plain}"
        );
        assert_eq!(n.set_ext("probe", "last/volts", Some(1.8.into())), Ok(true));
        assert_eq!(
            n.set_ext("probe", "last/volts", Some(1.8.into())),
            Ok(false)
        );
        assert_eq!(n.ext("probe", "last/volts"), Some(&serde_json::json!(1.8)));
        assert!(n.ext.contains_key("plugin:probe/last/volts"));
        assert_eq!(n.set_ext("Bad Id", "k", None), Err(ExtError::BadKey));
        assert_eq!(n.set_ext("p", "", None), Err(ExtError::BadKey));
        let big = "x".repeat(MAX_EXT_BYTES);
        assert_eq!(
            n.set_ext("probe", "big", Some(big.into())),
            Err(ExtError::TooBig)
        );
        // Round trip, and old readers' records (no ext) still load.
        let back: Note = serde_json::from_str(&serde_json::to_string(&n).unwrap()).unwrap();
        assert_eq!(back, n);
        let old: Note = serde_json::from_str(&plain).unwrap();
        assert!(old.ext.is_empty());
        assert_eq!(n.set_ext("probe", "last/volts", None), Ok(true));
        assert!(n.ext.is_empty());
    }

    #[test]
    fn tags() {
        assert_eq!(
            extract_tags(
                "#Replaced U7, (#reflowed) then #replaced again. pin #3 a#b #missing-cap."
            ),
            ["replaced", "reflowed", "missing-cap"]
        );
        assert!(extract_tags("# heading").is_empty());
        assert_eq!(extract_tags("#über"), ["über"]);
    }

    #[test]
    fn edits() {
        let mut n = Note::new(Target::part("U7"), "  #shorted to ground  ");
        assert_eq!(n.text, "#shorted to ground");
        assert!(n.has_tag("#Shorted"));
        let t = n.meta.updated_ms;
        assert!(!n.set_text("#shorted to ground "));
        assert!(n.set_text("fixed #replaced"));
        assert!(n.meta.updated_ms > t);
        assert_eq!(n.tags, ["replaced"]);
        let big = "é".repeat(MAX_NOTE_BYTES);
        n.set_text(&big);
        assert!(n.text.len() <= MAX_NOTE_BYTES);
    }

    #[test]
    fn json_is_flat() {
        let n = Note::new(Target::net("VBUS"), "x");
        let j = serde_json::to_string(&n).unwrap();
        assert!(j.contains(r#""created_ms":"#), "{j}");
        assert!(
            !j.contains("deleted_ms") && !j.contains("photos") && !j.contains("author"),
            "{j}"
        );
        assert_eq!(serde_json::from_str::<Note>(&j).unwrap(), n);
    }
}
