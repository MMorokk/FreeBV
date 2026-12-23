//! Permissions a plugin declares in its manifest and the user grants.
//!
//! A permission is a string such as `board.read` or `net:api.example.com`.
//! Unknown strings are refused when a manifest is read, so a typo can never
//! turn into an unchecked power. No permission covers secrets (the FZ key,
//! server tokens), other plugins' data, file paths, processes or native
//! code: there is simply no host call for them.

use std::fmt;

/// One permission.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    /// Read the open board and the selection.
    BoardRead,
    /// Draw highlights and labels over the board.
    BoardAnnotate,
    /// Select and show parts, nets and pins.
    ViewNavigate,
    UiPanel,
    UiCommand,
    NotesRead,
    NotesWrite,
    /// Open a file the user picks in FreeBV's own dialog (planned).
    FileOpenPicker,
    /// A small private store kept between runs.
    FilePluginDir,
    /// HTTPS to one host, exactly as written (lower case, no port).
    Net(String),
    /// Calls to the FreeBV server in use (planned).
    ServerCall,
    ClipboardWrite,
    FormatParse,
    FormatExport,
    /// Server plugins: their own key-value store on the server.
    ServerKv,
    /// Server plugins: the start of uploaded files.
    UploadRead,
    /// Server plugins: submissions waiting for review.
    SubmissionRead,
    /// Server plugins: the text of files being indexed.
    SearchRead,
    /// Server plugins: set what an approved submission earns in AI credits.
    AiReward,
    /// Server plugins: AI conversations on their way to the AI service.
    AiRead,
}

/// How much a permission could hurt if misused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    Low,
    Medium,
    High,
}

impl Permission {
    /// Parses a manifest string. `None` for anything unknown.
    pub fn parse(s: &str) -> Option<Permission> {
        use Permission::*;
        Some(match s {
            "board.read" => BoardRead,
            "board.annotate" => BoardAnnotate,
            "view.navigate" => ViewNavigate,
            "ui.panel" => UiPanel,
            "ui.command" => UiCommand,
            "notes.read" => NotesRead,
            "notes.write" => NotesWrite,
            "file.open-picker" => FileOpenPicker,
            "file.plugin-dir" => FilePluginDir,
            "server.call" => ServerCall,
            "clipboard.write" => ClipboardWrite,
            "format.parse" => FormatParse,
            "format.export" => FormatExport,
            "server.kv" => ServerKv,
            "upload.read" => UploadRead,
            "submission.read" => SubmissionRead,
            "search.read" => SearchRead,
            "ai.reward" => AiReward,
            "ai.read" => AiRead,
            _ => {
                let host = s.strip_prefix("net:")?;
                if !valid_host(host) {
                    return None;
                }
                Net(host.to_owned())
            }
        })
    }

    /// What the install screen says, in plain words.
    pub fn describe(&self) -> String {
        use Permission::*;
        match self {
            BoardRead => "Read the board that is open".into(),
            BoardAnnotate => "Add highlights, labels and marks over the board".into(),
            ViewNavigate => "Select and show parts, nets and pins".into(),
            UiPanel => "Add a panel".into(),
            UiCommand => "Add menu commands".into(),
            NotesRead => "Read your notes on the open board".into(),
            NotesWrite => "Add notes to the open board".into(),
            FileOpenPicker => "Open a file you choose".into(),
            FilePluginDir => "Keep its own data".into(),
            Net(h) => format!("Connect to {h} over the internet"),
            ServerCall => "Talk to the FreeBV server you are using".into(),
            ClipboardWrite => "Copy text to the clipboard".into(),
            FormatParse => "Open a board file format".into(),
            FormatExport => "Save a board file format".into(),
            ServerKv => "Keep its own data on the server".into(),
            UploadRead => "Check files people upload".into(),
            SubmissionRead => "Look at submissions waiting for review".into(),
            SearchRead => "Read files' text while they are indexed".into(),
            AiReward => "Decide how many AI credits approved submissions earn".into(),
            AiRead => "Read what members ask the server's AI, and refuse questions".into(),
        }
    }

    /// Only server plugins may hold it.
    pub fn server_only(&self) -> bool {
        use Permission::*;
        matches!(
            self,
            ServerKv | UploadRead | SubmissionRead | SearchRead | AiReward | AiRead
        )
    }

    pub fn risk(&self) -> Risk {
        use Permission::*;
        match self {
            Net(_) | AiRead => Risk::High,
            NotesRead | NotesWrite | FileOpenPicker | ServerCall | UploadRead | SubmissionRead
            | SearchRead | AiReward => Risk::Medium,
            _ => Risk::Low,
        }
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Permission::*;
        let s = match self {
            BoardRead => "board.read",
            BoardAnnotate => "board.annotate",
            ViewNavigate => "view.navigate",
            UiPanel => "ui.panel",
            UiCommand => "ui.command",
            NotesRead => "notes.read",
            NotesWrite => "notes.write",
            FileOpenPicker => "file.open-picker",
            FilePluginDir => "file.plugin-dir",
            ServerCall => "server.call",
            ClipboardWrite => "clipboard.write",
            FormatParse => "format.parse",
            FormatExport => "format.export",
            ServerKv => "server.kv",
            UploadRead => "upload.read",
            SubmissionRead => "submission.read",
            SearchRead => "search.read",
            AiReward => "ai.reward",
            AiRead => "ai.read",
            Net(h) => return write!(f, "net:{h}"),
        };
        f.write_str(s)
    }
}

/// A DNS name in lower case: letters, digits, `-` and dots, at least one
/// dot, no port, no wildcard, and not an IP address (the last label needs a
/// letter), so a grant always names a host the user can recognise.
pub fn valid_host(h: &str) -> bool {
    h.len() <= 253
        && h.rsplit('.')
            .next()
            .is_some_and(|tld| tld.bytes().any(|b| b.is_ascii_lowercase()))
        && h.contains('.')
        && !h.starts_with('.')
        && !h.ends_with('.')
        && !h.contains("..")
        && h.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// The permissions a plugin holds right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grants(Vec<Permission>);

impl Grants {
    pub fn new(mut list: Vec<Permission>) -> Grants {
        list.sort();
        list.dedup();
        Grants(list)
    }

    pub fn has(&self, p: &Permission) -> bool {
        self.0.contains(p)
    }

    /// `Ok` if granted, else an error message naming the permission.
    pub fn check(&self, p: &Permission) -> Result<(), String> {
        if self.has(p) {
            Ok(())
        } else {
            Err(format!("permission {p} not granted"))
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Permission> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_unknowns() {
        for s in [
            "board.read",
            "board.annotate",
            "view.navigate",
            "ui.panel",
            "ui.command",
            "notes.read",
            "notes.write",
            "file.open-picker",
            "file.plugin-dir",
            "server.call",
            "clipboard.write",
            "format.parse",
            "format.export",
            "server.kv",
            "upload.read",
            "submission.read",
            "search.read",
            "ai.reward",
            "ai.read",
            "net:api.example.com",
        ] {
            assert_eq!(Permission::parse(s).unwrap().to_string(), s);
        }
        for bad in [
            "board.write",
            "fs.read",
            "net:",
            "net:*.example.com",
            "net:Example.com",
            "net:example.com:443",
            "net:localhost",
            "net:127.0.0.1",
            "net:a..b",
            "net:https://x.com",
            "BOARD.READ",
        ] {
            assert_eq!(Permission::parse(bad), None, "{bad}");
        }
        assert_eq!(Permission::parse("net:x.io").unwrap().risk(), Risk::High);
    }

    #[test]
    fn grants_check() {
        let g = Grants::new(vec![Permission::BoardRead, Permission::BoardRead]);
        assert!(g.check(&Permission::BoardRead).is_ok());
        assert_eq!(
            g.check(&Permission::ClipboardWrite).unwrap_err(),
            "permission clipboard.write not granted"
        );
    }
}
