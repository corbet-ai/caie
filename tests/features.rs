//! What a library user compiles.

use std::process::Command;

#[test]
fn without_default_features_there_is_no_command_line_parser() {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--no-default-features", "--edges", "normal"])
        .args(["--prefix", "none", "--locked", "--offline"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8(output.stdout).unwrap();
    assert!(tree.contains("serde_json "), "{tree}");
    assert!(!tree.lines().any(|line| line.starts_with("clap")), "{tree}");
}
