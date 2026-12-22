//! Signatures of releases.
//!
//! `SHA256SUMS` sits in the same GitHub release as the files it lists, so
//! on its own it only catches broken downloads. `SHA256SUMS.minisig` signs
//! it with a key whose public half is built into FreeBV
//! (`packaging/release.pub`). The signature's trusted comment names the
//! release, so an old signed release can't be passed off as a newer one.

use std::io::Cursor;

use freebv_plugin_host::package::parse_key;

/// The signature's file name in a release.
pub const SIG_NAME: &str = "SHA256SUMS.minisig";
/// Largest signature file read.
pub const MAX_SIG: u64 = 16 << 10;

const KEY_FILE: &str = include_str!("../../../packaging/release.pub");

/// The keys built into this FreeBV. Empty: releases aren't signed yet.
pub fn keys() -> Vec<&'static str> {
    parse_keys(KEY_FILE)
}

fn parse_keys(file: &str) -> Vec<&str> {
    file.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// The trusted comment the release workflow signs with.
fn comment(tag: &str) -> String {
    format!("FreeBV release {tag}")
}

/// Checks that `sums` was signed for the release `tag` with one of `keys`.
pub fn verify(keys: &[&str], sums: &[u8], sig: &str, tag: &str) -> Result<(), String> {
    let sig = minisign::SignatureBox::from_string(sig)
        .map_err(|e| format!("The release's signature can't be read: {e}"))?;
    let signed = keys
        .iter()
        .filter_map(|k| parse_key(k).ok())
        .any(|k| minisign::verify(&k, &sig, Cursor::new(sums), true, false, false).is_ok());
    if !signed {
        return Err("The release is not signed with FreeBV's key, so it was not installed.".into());
    }
    if sig.trusted_comment().ok().as_deref() != Some(comment(tag).as_str()) {
        return Err(format!(
            "The release's signature is not for {tag}, so it was not installed."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMS: &[u8] = b"00  FreeBV.AppImage\n";

    fn keypair() -> minisign::KeyPair {
        minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap()
    }

    fn sign(kp: &minisign::KeyPair, data: &[u8], comment: &str) -> String {
        minisign::sign(None, &kp.sk, Cursor::new(data), Some(comment), None)
            .unwrap()
            .into_string()
    }

    #[test]
    fn accepts_only_this_release_signed_with_a_known_key() {
        let (kp, other) = (keypair(), keypair());
        let (key, key2) = (kp.pk.to_base64(), other.pk.to_base64());
        let sig = sign(&kp, SUMS, "FreeBV release v1.2.0");
        assert_eq!(verify(&[&key], SUMS, &sig, "v1.2.0"), Ok(()));
        // Any of the listed keys will do, so a key can be replaced.
        assert_eq!(verify(&[&key2, &key], SUMS, &sig, "v1.2.0"), Ok(()));

        let refused = |keys: &[&str], sums: &[u8], sig: &str, tag: &str| {
            assert!(verify(keys, sums, sig, tag).is_err());
        };
        refused(&[&key2], SUMS, &sig, "v1.2.0");
        refused(&[], SUMS, &sig, "v1.2.0");
        refused(&[&key], b"11  FreeBV.AppImage\n", &sig, "v1.2.0");
        refused(&[&key], SUMS, "junk", "v1.2.0");
        // An old release offered under a newer tag.
        refused(&[&key], SUMS, &sig, "v1.3.0");
        // The comment is signed too, so it can't be edited to fit.
        let edited = sig.replace("v1.2.0", "v1.3.0");
        refused(&[&key], SUMS, &edited, "v1.3.0");
    }

    #[test]
    fn accepts_what_the_release_script_makes() {
        // From `scripts/sign-release.sh` with a throwaway key.
        let key = "RWSR0AyblegcXMBGXzQUfGzajU/pZSA8dTykyhJKiGFj0SMv2baM/jsK";
        let sig = "\
untrusted comment: signature from minisign secret key
RUSR0AyblegcXBmfjdRK2Vh6h7c6clEtMAIGViGBwQZyuW0vZs4azA8igaJalPkhb94mKbjDCvLjTmlxVxAhZdXqp+RXZFsEdAs=
trusted comment: FreeBV release v1.2.0
Bm+bB1Fgb4uy1SKIFudKTpjU80LIGCb6bZPNY+ginaINHyXWTshHADxumqd6UZ/7F18tZRXZigmOjQNqnjU2Dw==
";
        assert_eq!(verify(&[key], SUMS, sig, "v1.2.0"), Ok(()));
    }

    #[test]
    fn reads_the_key_file() {
        assert_eq!(parse_keys("# note\n\nAAA\n BBB \n"), ["AAA", "BBB"]);
        assert!(parse_keys("# none yet\n").is_empty());
        for k in keys() {
            parse_key(k).unwrap();
        }
    }
}
