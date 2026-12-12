//! Headless command-line validation before a native window is opened.

use std::process::Command;

#[test]
fn csv_launch_requires_the_feature_table() {
    let output = Command::new(env!("CARGO_BIN_EXE_qcmxp-gui"))
        .args(["--data", "Data.csv", "--run"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--features"));
}
