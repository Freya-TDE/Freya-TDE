//! Shared helpers of the integration tests: stand-in programs written in
//! Python, so the same test runs on Linux, macOS and Windows.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// The Python interpreter (`python3`, on Windows `python`), if installed.
pub fn python() -> Option<&'static str> {
    let name = if cfg!(windows) { "python" } else { "python3" };
    std::process::Command::new(name)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|_| name)
}

/// A Python string literal for `path` (backslashes escaped).
pub fn py_str(path: &Path) -> String {
    format!("{:?}", path.display().to_string())
}

/// Writes a stand-in program `name` that runs the Python `source`: on Linux
/// and macOS an executable script, on Windows `name.cmd` next to `name.py`
/// (like the `.cmd` files npm installs, started through `cmd /C`). Returns
/// the path to start.
pub fn fake_program(dir: &Path, name: &str, source: &str) -> PathBuf {
    if cfg!(windows) {
        std::fs::write(dir.join(format!("{name}.py")), source).unwrap();
        let cmd = dir.join(format!("{name}.cmd"));
        std::fs::write(
            &cmd,
            format!("@python -X utf8 -u \"%~dp0{name}.py\" %*\r\n"),
        )
        .unwrap();
        cmd
    } else {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/usr/bin/env python3\n{source}")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }
}
