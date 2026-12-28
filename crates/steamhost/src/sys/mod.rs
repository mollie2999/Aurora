//! What differs per OS: loading Valve's library, reading its RTTI class
//! names, spotting a running official client, and leaving the process.
//! Shared: which builds of that library may be used at all.

use sha2::{Digest, Sha256};
use std::path::Path;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "linux")]
mod slots;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// SHA-256 of the engine files whose slot numbers in `engine` were checked by
/// a person. Valve reorders the methods between builds without renaming the
/// classes, so on Linux another build is refused before it is loaded, unless
/// `slots` finds the expected methods in it.
const KNOWN_BUILDS: &[&str] = &[
    // linux64/steamclient.so, public beta 1798075442 (24 December 2026).
    // Checked by reading the file, not by a sign-in.
    "2bba9e0b2a02e5232ae7e98568203630bf17290733c2320b8acccb620918b815",
    // steamclient64.dll 11.23.65.88, the build `windows_profile` is made for.
    "669fa08e259277fbf5a1dfe15ce88afe734e89151194304b44d92f418dcc985b",
];

/// How the errors about a build the host can't use begin.
pub const UNSUPPORTED: &str = "unsupported Steam build";

/// Refuse an engine file that isn't one of [`KNOWN_BUILDS`] and whose slots
/// can't be shown to hold the methods `engine` calls. The file is only read.
/// shortcut: `slots` can't read a DLL, so on Windows any build passes with a
/// line in the log, and only the class names and addresses are checked when it
/// is loaded. Refuse there too once `slots` reads DLLs.
pub fn check_build(engine: &Path) -> Result<(), String> {
    let file = std::fs::read(engine).map_err(|e| format!("{}: {e}", engine.display()))?;
    let hash = sha256(&file);
    if KNOWN_BUILDS.contains(&hash.as_str()) {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        slots::check(&file).map_err(|why| format!("{UNSUPPORTED}: {} with SHA-256 {hash}: {why}", engine.display()))
    }
    #[cfg(windows)]
    {
        eprintln!("{} with SHA-256 {hash} isn't a checked build", engine.display());
        Ok(())
    }
}

/// Refuse an engine file that isn't one of [`KNOWN_BUILDS`], for `probe`,
/// which calls more slots than the check of the methods covers.
pub fn check_listed(engine: &Path) -> Result<(), String> {
    let file = std::fs::read(engine).map_err(|e| format!("{}: {e}", engine.display()))?;
    let hash = sha256(&file);
    if KNOWN_BUILDS.contains(&hash.as_str()) { Ok(()) } else { Err(format!("{UNSUPPORTED}: SHA-256 {hash} isn't in the list")) }
}

fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_files_are_refused_with_their_hash() {
        let file = std::env::temp_dir().join(format!("steamhost-build-{}", std::process::id()));
        std::fs::write(&file, b"abc").unwrap();
        let err = check_listed(&file).unwrap_err();
        #[cfg(target_os = "linux")]
        assert!(check_build(&file).unwrap_err().starts_with(UNSUPPORTED));
        #[cfg(windows)]
        assert_eq!(check_build(&file), Ok(()));
        std::fs::remove_file(&file).unwrap();
        assert!(err.starts_with(UNSUPPORTED), "{err}");
        // The SHA-256 of "abc", as a line to add to the list would have it.
        assert!(err.contains("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"), "{err}");
        // No file: an ordinary error, not a build we don't know.
        assert!(!check_build(&file).unwrap_err().starts_with(UNSUPPORTED));
        for build in KNOWN_BUILDS {
            assert!(build.len() == 64 && build.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{build}");
        }
    }
}
