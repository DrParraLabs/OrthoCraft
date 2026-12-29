//! Integration tests verifying `orthocraft-cli` exit codes & JSON output contracts (B4, B5, B9).

use std::process::Command;

fn cli_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_orthocraft-cli"))
}

#[test]
fn bolton_without_args_exits_2_with_stderr() {
    let out = cli_bin().arg("bolton").output().expect("run cli");
    assert_eq!(
        out.status.code(),
        Some(2),
        "expected exit 2 for missing bolton args, got {:?}, stdout={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        !out.stderr.is_empty(),
        "expected usage message on stderr for missing bolton args"
    );
}

#[test]
fn bolton_with_valid_args_succeeds() {
    let out = cli_bin()
        .args(["bolton", "46.0", "35.5", "95.0", "86.5"])
        .output()
        .expect("run cli");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");
    assert!(parsed["anterior_6"].is_object());
    assert!(parsed["overall_12"].is_object());
}

#[test]
fn unknown_command_exits_2_with_stderr() {
    let out = cli_bin().arg("frobnicate").output().expect("run cli");
    assert_eq!(out.status.code(), Some(2));
    assert!(!out.stderr.is_empty());
}

#[test]
fn missing_required_args_exit_2() {
    for args in [
        vec!["stl-info"],
        vec!["icp"],
        vec!["icp", "a.stl"],
        vec!["segment"],
        vec!["segment", "a.stl"],
        vec!["segment", "a.stl", "invalid_arch"],
        vec!["ceph"],
        vec!["build-base"],
        vec!["build-base", "in.stl"],
        vec!["build-base", "in.stl", "out.stl", "invalid_arch"],
        vec!["build-base", "in.stl", "out.stl", "upper", "invalid_style"],
        vec!["icp", "a.stl", "b.stl", "NaN"],
        vec!["icp", "a.stl", "b.stl", "0.0"],
    ] {
        let out = cli_bin().args(&args).output().expect("run cli");
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for args {args:?}, got {:?}",
            out.status.code()
        );
        assert!(!out.stderr.is_empty());
    }
}
