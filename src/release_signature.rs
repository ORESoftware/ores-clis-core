//! Checks a release that was signed with minisign.
//!
//! One signature covers the `SHA256SUMS` file of a release and, in its trusted comment, which
//! release that is. So an older signed release can't be offered under a newer version.

use minisign_verify::{PublicKey, Signature};

/// The file with the checksums of all archives in a release.
pub(crate) const CHECKSUMS: &str = "SHA256SUMS";
/// The signature that `minisign -S -m SHA256SUMS` makes with an Ed25519 key.
pub(crate) const SIGNATURE: &str = "SHA256SUMS.minisig";

/// Returns the SHA-256 of `asset` when one of `keys` signed `checksums` for this release.
pub(crate) fn signed_checksum(
    keys: &[&str],
    repository: &str,
    tag: &str,
    checksums: &[u8],
    signature: &[u8],
    asset: &str,
) -> Result<String, String> {
    let signature = std::str::from_utf8(signature)
        .map_err(|_| format!("{SIGNATURE} is not valid UTF-8"))
        .and_then(|text| {
            Signature::decode(text).map_err(|error| format!("{SIGNATURE} is not valid: {error}"))
        })?;
    let keys = keys
        .iter()
        .map(|key| PublicKey::from_base64(key))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("a signing key built into this program is not valid: {error}"))?;
    if !keys
        .iter()
        .any(|key| key.verify(checksums, &signature, false).is_ok())
    {
        return Err(format!(
            "{CHECKSUMS} of {tag} is not signed with a key this program trusts"
        ));
    }

    let release = format!("{repository} {tag}");
    if signature.trusted_comment() != release {
        return Err(format!(
            "the signature is for {:?}, not for {release:?}",
            signature.trusted_comment()
        ));
    }

    let text =
        std::str::from_utf8(checksums).map_err(|_| format!("{CHECKSUMS} is not valid UTF-8"))?;
    let mut found = text
        .lines()
        .filter_map(|line| line.split_once("  ").or_else(|| line.split_once(" *")))
        .filter(|(_, name)| *name == asset)
        .map(|(sum, _)| sum);
    match (found.next(), found.next()) {
        (Some(sum), None) if sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Ok(sum.to_ascii_lowercase())
        }
        _ => Err(format!(
            "{CHECKSUMS} does not have exactly one SHA-256 for {asset}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::signed_checksum;

    // Throwaway keys: only these files were ever signed with them.
    const KEY: &str = include_str!("../tests/fixtures/release-signature/main.pub");
    const SPARE: &str = include_str!("../tests/fixtures/release-signature/spare.pub");
    const SUMS: &[u8] = include_bytes!("../tests/fixtures/release-signature/SHA256SUMS");
    const BY_MAIN: &[u8] = include_bytes!("../tests/fixtures/release-signature/main.minisig");
    const BY_SPARE: &[u8] = include_bytes!("../tests/fixtures/release-signature/spare.minisig");
    const BY_OTHER: &[u8] = include_bytes!("../tests/fixtures/release-signature/other.minisig");

    fn key(file: &'static str) -> &'static str {
        file.lines().nth(1).unwrap()
    }

    fn check(tag: &str, sums: &[u8], signature: &[u8], asset: &str) -> Result<String, String> {
        signed_checksum(
            &[key(KEY), key(SPARE)],
            "owner/tool",
            tag,
            sums,
            signature,
            asset,
        )
    }

    #[test]
    fn either_key_can_sign_a_release() {
        for signature in [BY_MAIN, BY_SPARE] {
            assert_eq!(
                check("v1.2.3", SUMS, signature, "tool-a.tar.gz"),
                Ok("a".repeat(64))
            );
        }
        assert_eq!(
            check("v1.2.3", SUMS, BY_MAIN, "tool-b.zip"),
            Ok("b".repeat(64))
        );
    }

    #[test]
    fn a_signature_by_another_key_is_refused() {
        let error = check("v1.2.3", SUMS, BY_OTHER, "tool-a.tar.gz").unwrap_err();
        assert!(error.contains("not signed with a key"), "{error}");
    }

    #[test]
    fn no_built_in_key_means_no_release_is_accepted() {
        let result = signed_checksum(&[], "owner/tool", "v1.2.3", SUMS, BY_MAIN, "tool-a.tar.gz");
        assert!(result.is_err());
    }

    #[test]
    fn a_damaged_built_in_key_is_reported() {
        let error = signed_checksum(
            &[key(KEY), "x"],
            "owner/tool",
            "v1.2.3",
            SUMS,
            BY_MAIN,
            "tool-a.tar.gz",
        )
        .unwrap_err();
        assert!(error.contains("built into this program"), "{error}");
    }

    #[test]
    fn changed_checksums_are_refused() {
        let changed = String::from_utf8_lossy(SUMS).replace("aa", "ab");
        assert!(check("v1.2.3", changed.as_bytes(), BY_MAIN, "tool-a.tar.gz").is_err());
    }

    #[test]
    fn a_changed_release_name_in_the_signature_is_refused() {
        let changed = String::from_utf8_lossy(BY_MAIN).replace("v1.2.3", "v1.2.4");
        assert_ne!(changed.as_bytes(), BY_MAIN);
        assert!(check("v1.2.4", SUMS, changed.as_bytes(), "tool-a.tar.gz").is_err());
    }

    #[test]
    fn a_signature_does_not_count_for_another_version_or_repository() {
        let error = check("v1.2.4", SUMS, BY_MAIN, "tool-a.tar.gz").unwrap_err();
        assert!(error.contains("v1.2.3"), "{error}");
        let result = signed_checksum(
            &[key(KEY)],
            "owner/other",
            "v1.2.3",
            SUMS,
            BY_MAIN,
            "tool-a.tar.gz",
        );
        assert!(result.is_err());
    }

    #[test]
    fn an_archive_needs_its_own_exact_line() {
        for name in ["tool", "tool-a", "tool-a.tar.gz.old", "ool-a.tar.gz", ""] {
            assert!(check("v1.2.3", SUMS, BY_MAIN, name).is_err(), "{name}");
        }
        // The fixture lists this name twice.
        assert!(check("v1.2.3", SUMS, BY_MAIN, "tool-twice.zip").is_err());
    }

    #[test]
    fn damaged_signature_files_are_refused() {
        let cut = &BY_MAIN[..BY_MAIN.len() / 2];
        for signature in [&b""[..], b"\n\n\n\n", b"\xff\xfe", cut, SUMS] {
            assert!(check("v1.2.3", SUMS, signature, "tool-a.tar.gz").is_err());
        }
    }
}
