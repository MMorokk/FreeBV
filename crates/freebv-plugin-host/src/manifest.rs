//! `plugin.toml`: what a plugin is, what it adds and what it may do.

use serde::Deserialize;

use crate::permission::Permission;

/// The plugin API versions this host runs (`api` in the manifest).
pub const API_VERSIONS: &[&str] = &["0.1"];

/// Longest id, name or other short field, in bytes.
const MAX_SHORT: usize = 64;
/// Longest description, in bytes.
const MAX_LONG: usize = 2000;

/// What kind of plugin, which picks the WIT world it implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Panels, commands and overlays in the app (`freebv:plugin/viewer`).
    Viewer,
    /// Board file formats (`freebv:plugin/format`).
    Format,
    /// Hooks inside FreeBV_SRV.
    Server,
}

impl Kind {
    /// The name manifests use.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Viewer => "viewer",
            Kind::Format => "format",
            Kind::Server => "server",
        }
    }
}

/// A board format a format plugin reads.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatDecl {
    /// Local id; the app shows it as `<plugin>/<id>`.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Lower is asked first; built-in formats use 0..100, so plugins come
    /// after them unless they ask otherwise (never below 100).
    #[serde(default = "default_order")]
    pub sniff_order: u32,
}

fn default_order() -> u32 {
    1000
}

/// A parsed and checked manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub licence: String,
    /// Where the source code is (https URL), if public.
    pub source: Option<String>,
    pub description: String,
    pub kind: Kind,
    pub api: String,
    /// The component file inside the package or folder.
    pub wasm: String,
    /// SHA-256 of the component, lower-case hex. Packages must have it.
    pub sha256: Option<String>,
    pub permissions: Vec<Permission>,
    pub formats: Vec<FormatDecl>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    version: String,
    publisher: String,
    #[serde(alias = "license")]
    licence: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    description: String,
    kind: Kind,
    api: String,
    wasm: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    formats: Vec<FormatDecl>,
}

/// A manifest could not be used.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ManifestError {
    #[error("plugin.toml: {0}")]
    Syntax(String),
    #[error("plugin.toml: {0}")]
    Invalid(String),
    #[error("plugin needs plugin API {0}; this FreeBV runs {1}")]
    Api(String, String),
}

/// Plugin ids: 2..=64 bytes of lower-case letters, digits and `-`,
/// starting with a letter. Ids are also folder and storage names.
pub fn valid_id(id: &str) -> bool {
    (2..=MAX_SHORT).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && !id.ends_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_version(v: &str) -> bool {
    let core = v.split(['-', '+']).next().unwrap_or("");
    let nums: Vec<&str> = core.split('.').collect();
    v.len() <= 32
        && nums.len() == 3
        && nums
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
}

fn printable(s: &str) -> bool {
    !s.chars().any(|c| c.is_control() && c != '\n')
}

fn invalid(msg: impl Into<String>) -> ManifestError {
    ManifestError::Invalid(msg.into())
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
        let raw: Raw = toml::from_str(text).map_err(|e| ManifestError::Syntax(e.to_string()))?;
        if !valid_id(&raw.id) {
            return Err(invalid(format!(
                "id {:?} must be 2 to 64 lower-case letters, digits or -",
                raw.id
            )));
        }
        for (field, v) in [
            ("name", &raw.name),
            ("publisher", &raw.publisher),
            ("licence", &raw.licence),
        ] {
            if v.trim().is_empty() || v.len() > MAX_SHORT || !printable(v) || v.contains('\n') {
                return Err(invalid(format!("{field} must be 1 to 64 characters")));
            }
        }
        if raw.description.len() > MAX_LONG || !printable(&raw.description) {
            return Err(invalid("description is too long"));
        }
        if !valid_version(&raw.version) {
            return Err(invalid(format!(
                "version {:?} is not like 1.2.3",
                raw.version
            )));
        }
        if !API_VERSIONS.contains(&raw.api.as_str()) {
            return Err(ManifestError::Api(raw.api, API_VERSIONS.join(", ")));
        }
        if let Some(src) = &raw.source {
            if !src.starts_with("https://") || src.len() > 300 || !printable(src) {
                return Err(invalid("source must be an https URL"));
            }
        }
        if raw.wasm.is_empty()
            || raw.wasm.len() > MAX_SHORT
            || !raw.wasm.ends_with(".wasm")
            || !(raw.wasm.bytes()).all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || raw.wasm.starts_with('.')
        {
            return Err(invalid("wasm must be a plain file name ending in .wasm"));
        }
        if let Some(h) = &raw.sha256 {
            if h.len() != 64
                || !h
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(invalid("sha256 must be 64 lower-case hex digits"));
            }
        }
        let mut permissions = Vec::new();
        for p in &raw.permissions {
            let perm =
                Permission::parse(p).ok_or_else(|| invalid(format!("unknown permission {p:?}")))?;
            if !permissions.contains(&perm) {
                permissions.push(perm);
            }
        }
        let has = |p: Permission| permissions.contains(&p);
        match raw.kind {
            Kind::Format => {
                if raw.formats.is_empty() || !has(Permission::FormatParse) {
                    return Err(invalid(
                        "a format plugin lists [[formats]] and the format.parse permission",
                    ));
                }
                if permissions.len() != 1 {
                    return Err(invalid(
                        "a format plugin may only ask for format.parse: it gets bytes in and returns a board",
                    ));
                }
            }
            Kind::Viewer | Kind::Server => {
                if !raw.formats.is_empty() {
                    return Err(invalid("only format plugins list [[formats]]"));
                }
                if has(Permission::FormatParse) || has(Permission::FormatExport) {
                    return Err(invalid("format permissions are for format plugins"));
                }
            }
        }
        match raw.kind {
            Kind::Server => {
                if let Some(p) = permissions.iter().find(|p| !p.server_only()) {
                    return Err(invalid(format!("{p} is not a server plugin permission")));
                }
            }
            _ => {
                if let Some(p) = permissions.iter().find(|p| p.server_only()) {
                    return Err(invalid(format!("{p} is only for server plugins")));
                }
            }
        }
        let mut seen = Vec::new();
        for f in &raw.formats {
            if !valid_id(&f.id) || seen.contains(&&f.id) {
                return Err(invalid(format!(
                    "format id {:?} is not valid or repeats",
                    f.id
                )));
            }
            seen.push(&f.id);
            if f.name.trim().is_empty() || f.name.len() > MAX_SHORT || !printable(&f.name) {
                return Err(invalid("format name must be 1 to 64 characters"));
            }
            if f.sniff_order < 100 {
                return Err(invalid(
                    "sniff_order below 100 is kept for built-in formats",
                ));
            }
            if f.extensions.len() > 16
                || f.extensions.iter().any(|e| {
                    e.is_empty()
                        || e.len() > 16
                        || !e
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                })
            {
                return Err(invalid(
                    "extensions are lower-case letters and digits, no dot",
                ));
            }
        }
        Ok(Manifest {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            publisher: raw.publisher,
            licence: raw.licence,
            source: raw.source,
            description: raw.description,
            kind: raw.kind,
            api: raw.api,
            wasm: raw.wasm,
            sha256: raw.sha256,
            permissions,
            formats: raw.formats,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
id = "hello"
name = "Hello"
version = "0.1.0"
publisher = "FreeBV examples"
licence = "MIT"
source = "https://github.com/MMorokk/FreeBV"
kind = "viewer"
api = "0.1"
wasm = "hello.wasm"
permissions = ["board.read", "ui.panel", "net:api.example.com", "board.read"]
"#;

    #[test]
    fn parses_a_good_manifest() {
        let m = Manifest::parse(GOOD).unwrap();
        assert_eq!(m.id, "hello");
        assert_eq!(m.kind, Kind::Viewer);
        assert_eq!(m.permissions.len(), 3);
    }

    #[test]
    fn refuses_bad_manifests() {
        let cases = [
            ("id = \"hello\"", "id = \"Hello\""),
            ("id = \"hello\"", "id = \"../x\""),
            ("version = \"0.1.0\"", "version = \"1\""),
            ("api = \"0.1\"", "api = \"9.0\""),
            ("wasm = \"hello.wasm\"", "wasm = \"../hello.wasm\""),
            ("wasm = \"hello.wasm\"", "wasm = \"hello.so\""),
            ("\"board.read\", \"ui.panel\"", "\"fs.read\""),
            ("\"board.read\", \"ui.panel\"", "\"format.parse\""),
            ("source = \"https", "source = \"http"),
            ("kind = \"viewer\"", "kind = \"native\""),
            ("api = \"0.1\"", "api = \"0.1\"\nentry = \"x\""),
        ];
        for (from, to) in cases {
            let text = GOOD.replace(from, to);
            assert_ne!(text, GOOD);
            assert!(Manifest::parse(&text).is_err(), "{to}");
        }
    }

    #[test]
    fn format_plugins_only_parse() {
        let base = GOOD
            .replace("kind = \"viewer\"", "kind = \"format\"")
            .replace(
                r#"permissions = ["board.read", "ui.panel", "net:api.example.com", "board.read"]"#,
                "permissions = [\"format.parse\"]\n[[formats]]\nid = \"csv\"\nname = \"CSV\"\nextensions = [\"csv\"]",
            );
        let m = Manifest::parse(&base).unwrap();
        assert_eq!(m.formats[0].sniff_order, 1000);
        let greedy = base.replace("[\"format.parse\"]", "[\"format.parse\", \"net:x.com\"]");
        assert!(Manifest::parse(&greedy).is_err());
        let early = base.replace("extensions", "sniff_order = 5\nextensions");
        assert!(Manifest::parse(&early).is_err());
    }

    #[test]
    fn server_plugins_hold_only_server_permissions() {
        let perms =
            r#"permissions = ["board.read", "ui.panel", "net:api.example.com", "board.read"]"#;
        let server = GOOD.replace("kind = \"viewer\"", "kind = \"server\"");
        let ok = server.replace(perms, r#"permissions = ["server.kv", "upload.read"]"#);
        assert_eq!(Manifest::parse(&ok).unwrap().kind, Kind::Server);
        // No viewer permissions (and so no network) on a server plugin.
        let greedy = server.replace(perms, r#"permissions = ["server.kv", "net:x.com"]"#);
        assert!(Manifest::parse(&greedy).is_err());
        // And no server permissions in the app.
        let viewer = GOOD.replace(perms, r#"permissions = ["upload.read"]"#);
        assert!(Manifest::parse(&viewer).is_err());
    }
}
