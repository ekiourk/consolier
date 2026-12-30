use std::process::Command;

/// Only test builds made by CI add a label, through `CONSOLIER_BUILD`.
#[test]
fn normal_build_shows_only_the_package_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_consolier"))
        .arg("--version")
        .output()
        .unwrap();
    let shown = String::from_utf8(out.stdout).unwrap();
    assert_eq!(shown, format!("consolier {}\n", env!("CARGO_PKG_VERSION")));
}
