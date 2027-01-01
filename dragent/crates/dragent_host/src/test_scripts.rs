//! Scripts that tests write and then run.

use std::{io::Write, path::Path, process::Command};

/// Write `text` as an executable file at `path`, through another process.
///
/// Linux refuses to run a file that is open for writing ("Text file busy").
/// Written by this process, the file stays open in every program another test
/// happens to start at that moment, until that program itself is running.
pub(crate) fn write_executable(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = writer.stdin.take().unwrap();
    input.write_all(text.as_bytes()).unwrap();
    drop(input);
    assert!(writer.wait().unwrap().success(), "{}", path.display());
}
