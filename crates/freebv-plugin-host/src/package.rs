//! `.fbvp` plugin packages: signed, so FreeBV can tell who made a plugin
//! and that nobody changed it since.
//!
//! A package is a tar archive compressed with zstd holding
//! `plugin.toml` (with the component's `sha256`), the component itself,
//! `plugin.sig` (a minisign Ed25519 signature of `plugin.toml`) and,
//! optionally, `plugin.pub` (the publisher's public key, used for files
//! installed outside a registry). Signing the manifest covers the
//! component through its hash.

use std::io::{Cursor, Read};

use sha2::Digest;

use crate::engine::componentize;
use crate::manifest::Manifest;
use crate::Error;

/// The file extension.
pub const EXTENSION: &str = "fbvp";
/// Largest package and largest unpacked file.
pub const MAX_PACKAGE: usize = 64 << 20;
const MAX_FILE: u64 = 64 << 20;
const MAX_SMALL: u64 = 64 << 10;

/// A package, read and checked for shape (not yet for its signature).
#[derive(Debug, Clone)]
pub struct Package {
    pub manifest: Manifest,
    /// `plugin.toml` exactly as signed.
    pub manifest_text: String,
    pub wasm: Vec<u8>,
    pub signature: String,
    /// The publisher key shipped inside, if any (base64).
    pub public_key: Option<String>,
}

fn bad(m: impl Into<String>) -> Error {
    Error::Load(m.into())
}

/// Lower-case hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A public key in its base64 form, checked.
pub fn parse_key(b64: &str) -> Result<minisign::PublicKey, Error> {
    let k =
        minisign::PublicKey::from_base64(b64.trim()).map_err(|e| bad(format!("bad key: {e}")))?;
    if k.algorithm() != minisign::KeyAlgorithm::Ed25519 {
        return Err(bad("only Ed25519 keys are accepted"));
    }
    Ok(k)
}

/// A short, readable key id for screens (`AB12 CD34 EF56 7890`).
pub fn key_id(b64: &str) -> String {
    match parse_key(b64) {
        Ok(k) => {
            let hex: String = k
                .keynum()
                .iter()
                .rev()
                .map(|b| format!("{b:02X}"))
                .collect();
            hex.as_bytes()
                .chunks(4)
                .map(|c| String::from_utf8_lossy(c).into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        }
        Err(_) => "invalid key".into(),
    }
}

impl Package {
    /// Unpacks and checks a package: only the expected plain files, sizes
    /// capped, the manifest valid and the component matching its hash.
    pub fn read(bytes: &[u8]) -> Result<Package, Error> {
        if bytes.len() > MAX_PACKAGE {
            return Err(bad("package is larger than 64 MiB"));
        }
        let dec = zstd::stream::read::Decoder::new(Cursor::new(bytes))
            .map_err(|e| bad(format!("not a FreeBV plugin package: {e}")))?;
        let mut ar = tar::Archive::new(dec.take(MAX_FILE * 2));
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let entries = ar
            .entries()
            .map_err(|e| bad(format!("not a FreeBV plugin package: {e}")))?;
        for e in entries {
            let mut e = e.map_err(|e| bad(format!("damaged package: {e}")))?;
            if !e.header().entry_type().is_file() {
                return Err(bad("package holds something other than plain files"));
            }
            let name = e
                .path()
                .ok()
                .and_then(|p| p.to_str().map(str::to_owned))
                .ok_or_else(|| bad("package file name is not text"))?;
            if name.contains(['/', '\\']) || name.starts_with('.') || name.len() > 64 {
                return Err(bad(format!("package file {name:?} is not allowed")));
            }
            if files.len() >= 8 || files.iter().any(|(n, _)| *n == name) {
                return Err(bad("package has too many or repeated files"));
            }
            let cap = if name.ends_with(".wasm") {
                MAX_FILE
            } else {
                MAX_SMALL
            };
            let mut data = Vec::new();
            (&mut e)
                .take(cap + 1)
                .read_to_end(&mut data)
                .map_err(|e| bad(format!("damaged package: {e}")))?;
            if data.len() as u64 > cap {
                return Err(bad(format!("{name} is too large")));
            }
            files.push((name, data));
        }
        let mut take = |n: &str| {
            files
                .iter()
                .position(|(f, _)| f == n)
                .map(|i| files.swap_remove(i).1)
        };
        let text = take("plugin.toml").ok_or_else(|| bad("package has no plugin.toml"))?;
        let manifest_text = String::from_utf8(text).map_err(|_| bad("plugin.toml is not UTF-8"))?;
        let manifest = Manifest::parse(&manifest_text).map_err(|e| bad(e.to_string()))?;
        let want = manifest
            .sha256
            .clone()
            .ok_or_else(|| bad("plugin.toml in a package must give sha256"))?;
        let wasm =
            take(&manifest.wasm).ok_or_else(|| bad(format!("package has no {}", manifest.wasm)))?;
        if sha256_hex(&wasm) != want {
            return Err(bad(format!("{} does not match its sha256", manifest.wasm)));
        }
        let sig = take("plugin.sig").ok_or_else(|| bad("package is not signed"))?;
        let signature = String::from_utf8(sig).map_err(|_| bad("plugin.sig is not text"))?;
        let public_key = match take("plugin.pub") {
            Some(k) => Some(
                String::from_utf8(k)
                    .map_err(|_| bad("plugin.pub is not text"))
                    .map(|k| pub_line(&k).to_owned())?,
            ),
            None => None,
        };
        if !files.is_empty() {
            return Err(bad(format!("package has unexpected file {}", files[0].0)));
        }
        Ok(Package {
            manifest,
            manifest_text,
            wasm,
            signature,
            public_key,
        })
    }

    /// Checks the signature against `key` (base64).
    pub fn verify(&self, key: &str) -> Result<(), Error> {
        verify(&self.manifest_text, &self.signature, key)
    }
}

/// The key line of a minisign `.pub` file (or the line itself).
fn pub_line(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("untrusted comment"))
        .unwrap_or("")
}

/// Checks a minisign signature of `manifest_text`.
pub fn verify(manifest_text: &str, signature: &str, key: &str) -> Result<(), Error> {
    let pk = parse_key(key)?;
    let sig = minisign::SignatureBox::from_string(signature)
        .map_err(|e| bad(format!("bad signature: {e}")))?;
    minisign::verify(
        &pk,
        &sig,
        Cursor::new(manifest_text.as_bytes()),
        true,
        false,
        false,
    )
    .map_err(|_| Error::Refused("the signature does not match this publisher's key".into()))
}

/// A new signing key pair: (secret key file text, public key base64).
/// The secret key is not password protected; keep it out of the repo.
pub fn generate_key() -> Result<(String, String), Error> {
    let kp = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
        .map_err(|e| bad(e.to_string()))?;
    let sk = kp
        .sk
        .to_box(Some("FreeBV plugin signing key"))
        .map_err(|e| bad(e.to_string()))?
        .into_string();
    Ok((sk, kp.pk.to_base64()))
}

/// Builds a signed package from a manifest and a built plugin (a component
/// or a wit-bindgen core module). Sets the manifest's `sha256`.
pub fn pack(manifest_text: &str, wasm: &[u8], secret_key: &str) -> Result<Vec<u8>, Error> {
    let wasm = componentize(wasm)?;
    let hash = sha256_hex(&wasm);
    // The hash goes first, before any [[formats]] table.
    let body: String = manifest_text
        .lines()
        .filter(|l| !l.trim_start().starts_with("sha256"))
        .map(|l| format!("{l}\n"))
        .collect();
    let text = format!("sha256 = \"{hash}\"\n{body}");
    let manifest = Manifest::parse(&text).map_err(|e| bad(e.to_string()))?;
    let sk = minisign::SecretKeyBox::from_string(secret_key)
        .and_then(|b| b.into_unencrypted_secret_key())
        .map_err(|e| bad(format!("bad secret key: {e}")))?;
    let pk = minisign::PublicKey::from_secret_key(&sk).map_err(|e| bad(e.to_string()))?;
    let comment = format!("{} {}", manifest.id, manifest.version);
    let sig = minisign::sign(
        Some(&pk),
        &sk,
        Cursor::new(text.as_bytes()),
        Some(&comment),
        None,
    )
    .map_err(|e| bad(e.to_string()))?
    .into_string();
    let mut tar = tar::Builder::new(Vec::new());
    let mut add = |name: &str, data: &[u8]| {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, name, data)
    };
    add("plugin.toml", text.as_bytes())
        .and_then(|_| add(&manifest.wasm, &wasm))
        .and_then(|_| add("plugin.sig", sig.as_bytes()))
        .and_then(|_| add("plugin.pub", pk.to_base64().as_bytes()))
        .map_err(|e| bad(e.to_string()))?;
    let raw = tar.into_inner().map_err(|e| bad(e.to_string()))?;
    zstd::stream::encode_all(Cursor::new(raw), 19).map_err(|e| bad(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const MANIFEST: &str = r#"id = "demo"
name = "Demo"
version = "1.0.0"
publisher = "Test"
licence = "MIT"
kind = "viewer"
api = "0.1"
wasm = "demo.wasm"
permissions = ["board.read"]
"#;

    /// The smallest component there is.
    fn component() -> Vec<u8> {
        vec![0, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00]
    }

    fn tar_zst(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut t = tar::Builder::new(Vec::new());
        for (n, d) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(d.len() as u64);
            h.set_cksum();
            t.append_data(&mut h, n, *d).unwrap();
        }
        zstd::stream::encode_all(Cursor::new(t.into_inner().unwrap()), 3).unwrap()
    }

    #[test]
    fn pack_read_verify() {
        let (sk, pk) = generate_key().unwrap();
        let bytes = pack(MANIFEST, &component(), &sk).unwrap();
        let p = Package::read(&bytes).unwrap();
        assert_eq!(p.manifest.id, "demo");
        assert_eq!(p.public_key.as_deref(), Some(pk.as_str()));
        p.verify(&pk).unwrap();
        assert_eq!(key_id(&pk).len(), 19);
        // Another key does not verify it.
        let (_, other) = generate_key().unwrap();
        assert!(matches!(p.verify(&other), Err(Error::Refused(_))));
    }

    #[test]
    fn tampering_is_caught() {
        let (sk, pk) = generate_key().unwrap();
        let p = Package::read(&pack(MANIFEST, &component(), &sk).unwrap()).unwrap();
        // A changed manifest (say, more permissions) breaks the signature.
        let more = p.manifest_text.replace(
            "[\"board.read\"]",
            "[\"board.read\", \"net:evil.example.org\"]",
        );
        assert!(verify(&more, &p.signature, &pk).is_err());
        // A changed component no longer matches the signed hash.
        let mut wasm = p.wasm.clone();
        wasm.push(0);
        let bytes = tar_zst(&[
            ("plugin.toml", p.manifest_text.as_bytes()),
            ("demo.wasm", &wasm),
            ("plugin.sig", p.signature.as_bytes()),
        ]);
        assert!(Package::read(&bytes)
            .unwrap_err()
            .to_string()
            .contains("sha256"));
    }

    #[test]
    fn odd_archives_are_refused() {
        let (sk, _) = generate_key().unwrap();
        let p = Package::read(&pack(MANIFEST, &component(), &sk).unwrap()).unwrap();
        let t = p.manifest_text.as_bytes();
        let s = p.signature.as_bytes();
        let w = p.wasm.as_slice();
        for (files, why) in [
            (vec![("plugin.toml", t), ("demo.wasm", w)], "not signed"),
            (
                vec![
                    ("plugin.toml", t),
                    ("demo.wasm", w),
                    ("plugin.sig", s),
                    ("sub/x", t),
                ],
                "not allowed",
            ),
            (
                vec![
                    ("plugin.toml", t),
                    ("demo.wasm", w),
                    ("plugin.sig", s),
                    ("extra.txt", t),
                ],
                "unexpected",
            ),
            (vec![("demo.wasm", w), ("plugin.sig", s)], "no plugin.toml"),
        ] {
            let e = Package::read(&tar_zst(&files)).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        assert!(Package::read(b"garbage").is_err());
        let unsigned = MANIFEST.replace("id = \"demo\"", "sha256 = \"00\"\nid = \"demo\"");
        assert!(Package::read(&tar_zst(&[("plugin.toml", unsigned.as_bytes())])).is_err());
    }
}
