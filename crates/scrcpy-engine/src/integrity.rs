//! Integrity checks for the scrcpy server jar.
//!
//! The jar is pushed to the device and executed with `app_process` as the
//! `shell` user, so a substituted jar is remote code execution on the phone.
//! Every copy of the jar shipped by this project must match the pinned hash
//! below. Do not "download the latest server at runtime": that would turn the
//! supply-chain pin into a remote-code-execution channel.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// SHA-256 of the scrcpy 4.1 server jar bundled with Android Desktop.
pub const SCRCPY_SERVER_SHA256: &str =
    "deacb991ed2509715160ffdc7907e47b4160eb30d1566217e9047fd5b8850cae";

/// Compute the SHA-256 of a file as lowercase hex.
///
/// Reads in bounded chunks so a large or special file cannot exhaust memory.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Fail closed unless `path` hashes to `expected`.
pub fn verify_sha256(path: &Path, expected: &str) -> Result<()> {
    let actual = sha256_file(path).map_err(|error| {
        Error::Server(format!(
            "could not read {} for its integrity check: {error}",
            path.display()
        ))
    })?;

    if !actual.eq_ignore_ascii_case(expected) {
        return Err(Error::Server(format!(
            "scrcpy server jar integrity check failed for {}: expected sha256 {expected}, got {actual}. \
             Refusing to push an untrusted jar.",
            path.display()
        )));
    }
    Ok(())
}

/// Verify the bundled scrcpy server jar before it is pushed to a device.
pub fn verify_server_jar(path: &Path) -> Result<()> {
    if !path.is_file() {
        return Err(Error::InvalidArgument(format!(
            "scrcpy server jar not found: {}",
            path.display()
        )));
    }
    verify_sha256(path, SCRCPY_SERVER_SHA256)
}

/// Best-effort defense in depth: compare the jar on the device with the host
/// copy after `adb push`.
///
/// A missing device-side `sha256sum` is not fatal (some OEM builds lack it),
/// but a hash that is present and different is fatal.
pub fn verify_remote_jar(actual: &str, expected: &str) -> Result<()> {
    let token = actual
        .split_whitespace()
        .find(|token| token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()));

    let Some(token) = token else {
        tracing::warn!("device sha256sum unavailable; skipping post-push verification");
        return Ok(());
    };

    if !token.eq_ignore_ascii_case(expected) {
        return Err(Error::Server(format!(
            "device-side scrcpy server jar does not match the host copy: expected {expected}, got {token}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_file(name: &str, content: &[u8]) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{name}-{unique}.bin"));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(content).unwrap();
        path
    }

    #[test]
    fn hashes_known_content() {
        // sha256("abc") is a well-known test vector.
        let path = temp_file("scrcpy-sha", b"abc");
        let hash = sha256_file(&path).unwrap();
        assert_eq!(
            hash,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn accepts_matching_hash_case_insensitively() {
        let path = temp_file("scrcpy-ok", b"abc");
        verify_sha256(
            &path,
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
        )
        .unwrap();
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn rejects_tampered_file() {
        let path = temp_file("scrcpy-bad", b"not the scrcpy server");
        let error = verify_sha256(&path, SCRCPY_SERVER_SHA256).unwrap_err();
        assert!(error.to_string().contains("integrity check failed"));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn rejects_missing_file() {
        let error = verify_server_jar(Path::new("/nonexistent/scrcpy-server.jar")).unwrap_err();
        assert!(error.to_string().contains("not found"));
    }

    #[test]
    fn bundled_jars_match_pin() {
        // Both shipped copies must match the constant. This test fails loudly
        // if the jar is replaced without updating the pin.
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let copies = [
            manifest.join("../../assets/scrcpy-server-v4.1.jar"),
            manifest.join("../../app/src-tauri/resources/scrcpy-server-v4.1.jar"),
        ];
        let mut found = 0;
        for copy in &copies {
            if copy.is_file() {
                verify_server_jar(copy).unwrap();
                found += 1;
            }
        }
        assert!(found > 0, "no bundled scrcpy server jar found");
    }

    #[test]
    fn remote_jar_parses_sha256sum_output() {
        let expected = "deacb991ed2509715160ffdc7907e47b4160eb30d1566217e9047fd5b8850cae";
        verify_remote_jar(
            &format!("{expected}  /data/local/tmp/scrcpy-server.jar"),
            expected,
        )
        .unwrap();
        let wrong = "0".repeat(64);
        assert!(verify_remote_jar(&format!("{wrong}  /data/local/tmp/x"), expected).is_err());
        // No hash at all (old toybox): tolerated with a warning.
        verify_remote_jar("sha256sum: not found", expected).unwrap();
    }
}
