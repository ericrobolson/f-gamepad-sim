#![cfg(feature = "cli")]
use std::{
    io::Write,
    process::{Command, Stdio},
};
fn run(cmd: &str, text: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_f-gamepad-sim"))
        .args([cmd, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
#[test]
fn offline() {
    let out = run("preview", "1,A\n2");
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap().lines().count(), 3);
    let bad = run("check", "1\n1,C");
    assert!(!bad.status.success());
    assert!(String::from_utf8(bad.stderr).unwrap().contains("line 2"));
}
