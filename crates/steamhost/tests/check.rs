//! `steamhost check`, whose exit code Aurora reads before it uses the host.

#[cfg(any(target_os = "linux", windows))]
#[test]
fn check_answers_with_its_exit_code() {
    let check = |file: &std::path::Path| {
        std::process::Command::new(env!("CARGO_BIN_EXE_steamhost")).arg("check").arg(file).output().unwrap().status.code()
    };
    let file = std::env::temp_dir().join(format!("steamhost-check-{}", std::process::id()));
    std::fs::write(&file, b"not a build of Steam").unwrap();
    // Windows: any build passes, see `sys::check_build`.
    assert_eq!(check(&file), Some(if cfg!(windows) { 0 } else { 3 }));
    std::fs::remove_file(&file).unwrap();
    // An unreadable file says nothing about its build.
    assert_eq!(check(&file), Some(1));
}
