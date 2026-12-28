use std::path::Path;

/// Write an executable script. It is installed by a separate process: if this
/// one held the file open for writing while another test forks, starting it
/// would fail with "text file busy".
pub(crate) fn write_executable(path: &Path, script: &str) {
    let source = path.with_extension("sh");
    std::fs::write(&source, script).unwrap();
    let status = std::process::Command::new("install")
        .args(["-m", "755"])
        .args([source.as_path(), path])
        .status()
        .unwrap();
    assert!(status.success());
}
