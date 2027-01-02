//! Console output when the launcher runs without a terminal.

use std::process::Command;

#[test]
fn a_pipe_receives_the_game_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_capsule"))
        .arg("--version")
        .output()
        .expect("the game starts");
    assert!(output.status.success(), "{output:?}");
    let version = String::from_utf8(output.stdout).expect("a version");
    assert_eq!(
        version.trim(),
        concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"))
    );
}
