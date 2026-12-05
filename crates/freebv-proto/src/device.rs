//! Devices: one product (a laptop model, a console) with any number of
//! boardviews (revisions, formats) and PDFs (schematics, boardview PDFs,
//! datasheets).

use serde::{Deserialize, Serialize};

use crate::{BlobId, Id, Meta, Record};

/// What a file in a device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileKind {
    Boardview,
    Schematic,
    /// A boardview drawn as a PDF.
    BoardviewPdf,
    Datasheet,
    Photo,
    #[default]
    #[serde(other)]
    Other,
}

impl FileKind {
    pub const ALL: [FileKind; 6] = [
        FileKind::Boardview,
        FileKind::Schematic,
        FileKind::BoardviewPdf,
        FileKind::Datasheet,
        FileKind::Photo,
        FileKind::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileKind::Boardview => "Boardview",
            FileKind::Schematic => "Schematic",
            FileKind::BoardviewPdf => "Boardview PDF",
            FileKind::Datasheet => "Datasheet",
            FileKind::Photo => "Photo",
            FileKind::Other => "Other",
        }
    }

    /// True for kinds that open in the PDF pane.
    pub fn is_pdf(self) -> bool {
        matches!(
            self,
            FileKind::Schematic | FileKind::BoardviewPdf | FileKind::Datasheet
        )
    }
}

/// A file's licence, as far as the person adding it knows. Servers can
/// refuse anything that is not [`Licence::is_open`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Licence {
    #[serde(rename = "CC0-1.0")]
    Cc0,
    #[serde(rename = "CC-BY-4.0")]
    CcBy,
    #[serde(rename = "CC-BY-SA-4.0")]
    CcBySa,
    /// Released under an open hardware licence (CERN-OHL, TAPR, …).
    #[serde(rename = "open-hardware")]
    OpenHardware,
    /// Made by the person sharing it.
    #[serde(rename = "own-work")]
    OwnWork,
    #[serde(rename = "proprietary")]
    Proprietary,
    #[default]
    #[serde(rename = "unknown", other)]
    Unknown,
}

impl Licence {
    pub const ALL: [Licence; 7] = [
        Licence::Cc0,
        Licence::CcBy,
        Licence::CcBySa,
        Licence::OpenHardware,
        Licence::OwnWork,
        Licence::Proprietary,
        Licence::Unknown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Licence::Cc0 => "CC0",
            Licence::CcBy => "CC BY",
            Licence::CcBySa => "CC BY-SA",
            Licence::OpenHardware => "Open hardware",
            Licence::OwnWork => "Own work",
            Licence::Proprietary => "Proprietary",
            Licence::Unknown => "Unknown",
        }
    }

    pub fn is_open(self) -> bool {
        !matches!(self, Licence::Proprietary | Licence::Unknown)
    }
}

/// One file of a device.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceFile {
    pub blob: BlobId,
    /// File name for display and for saving (never used as a path as is).
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub kind: FileKind,
    #[serde(default)]
    pub licence: Licence,
    /// Board revision or a short description (`rev 3`, `EVT`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// A device and its files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: Id,
    /// `MacBook Pro 13" A2338`.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub brand: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// The board number (`820-02020`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub board_number: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub files: Vec<DeviceFile>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl Device {
    pub fn new(name: &str) -> Device {
        Device {
            id: Id::new(),
            name: name.trim().to_string(),
            brand: String::new(),
            model: String::new(),
            board_number: String::new(),
            tags: Vec::new(),
            files: Vec::new(),
            meta: Meta::now(),
        }
    }

    pub fn file(&self, blob: &BlobId) -> Option<&DeviceFile> {
        self.files.iter().find(|f| &f.blob == blob)
    }

    /// Adds a file, or updates the kind and name of one already there.
    /// Returns true when something changed.
    pub fn add_file(&mut self, file: DeviceFile) -> bool {
        match self.files.iter_mut().find(|f| f.blob == file.blob) {
            Some(f) if *f == file => false,
            Some(f) => {
                *f = file;
                self.meta.touch();
                true
            }
            None => {
                self.files.push(file);
                self.meta.touch();
                true
            }
        }
    }

    pub fn remove_file(&mut self, blob: &BlobId) -> bool {
        let n = self.files.len();
        self.files.retain(|f| &f.blob != blob);
        let changed = self.files.len() != n;
        if changed {
            self.meta.touch();
        }
        changed
    }

    pub fn boardviews(&self) -> impl Iterator<Item = &DeviceFile> {
        self.files.iter().filter(|f| f.kind == FileKind::Boardview)
    }

    pub fn pdfs(&self) -> impl Iterator<Item = &DeviceFile> {
        self.files.iter().filter(|f| f.kind.is_pdf())
    }
}

impl Record for Device {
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

/// A file name safe to create in a folder: no path separators, no
/// leading dots, no control or reserved characters, not a reserved
/// Windows name, at most 120 characters. Never empty.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = base
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .to_string();
    if s.chars().count() > 120 {
        // Keep the extension.
        let ext: String = match s.rfind('.') {
            Some(i) if s.len() - i <= 10 => s[i..].to_string(),
            _ => String::new(),
        };
        let keep = 120 - ext.chars().count();
        s = s.chars().take(keep).collect::<String>() + &ext;
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if s.is_empty() || reserved {
        s = format!("file_{s}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        let mut d = Device::new(" MacBook A2338 ");
        let f = DeviceFile {
            blob: BlobId::of(b"s"),
            name: "Schematic.pdf".into(),
            size: 1,
            kind: FileKind::Schematic,
            licence: Licence::Unknown,
            label: String::new(),
        };
        assert!(d.add_file(f.clone()));
        assert!(!d.add_file(f.clone()));
        assert_eq!(d.pdfs().count(), 1);
        assert_eq!(d.boardviews().count(), 0);
        let j = serde_json::to_string(&d).unwrap();
        assert!(
            j.contains(r#""kind":"schematic","licence":"unknown""#),
            "{j}"
        );
        assert_eq!(serde_json::from_str::<Device>(&j).unwrap(), d);
        // Unknown kinds and licences from newer versions still load.
        let j2 = j
            .replace("\"schematic\"", "\"hologram\"")
            .replace("\"unknown\"", "\"WTFPL\"");
        let d2: Device = serde_json::from_str(&j2).unwrap();
        assert_eq!(d2.files[0].kind, FileKind::Other);
        assert_eq!(d2.files[0].licence, Licence::Unknown);
        assert!(d.remove_file(&f.blob));
        assert_eq!(d.name, "MacBook A2338");
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("C:\\x\\board.brd"), "board.brd");
        assert_eq!(safe_file_name("..."), "file_");
        assert_eq!(safe_file_name("CON.txt"), "file_CON.txt");
        assert_eq!(safe_file_name("a<b>:c.pdf"), "a_b__c.pdf");
        assert_eq!(safe_file_name(".hidden"), "hidden");
        let long = format!("{}.pdf", "x".repeat(300));
        let s = safe_file_name(&long);
        assert_eq!(s.chars().count(), 120);
        assert!(s.ends_with(".pdf"));
    }
}
