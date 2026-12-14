// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Finding the installed Disk Atlas.

use std::ffi::OsString;
use std::path::PathBuf;

/// An environment variable naming the Disk Atlas program to run, before any search: for a
/// portable copy, a development build, or tests.
pub const PROGRAM_ENV: &str = "ATLAS_PICKER_PROGRAM";

/// The program's file name.
#[cfg(windows)]
const PROGRAM: &str = "disk-atlas.exe";
#[cfg(not(windows))]
const PROGRAM: &str = "disk-atlas";

/// The installed Disk Atlas program, or `None`.
///
/// [`PROGRAM_ENV`] first. Then on Windows the installer's entries (Apps & features'
/// `InstallLocation`, per user then for all users, then `App Paths`); on macOS the app bundle
/// LaunchServices knows by [`crate::MACOS_BUNDLE_ID`], then `/Applications` and
/// `~/Applications`; on Linux nothing before `PATH`. Then `PATH`. Last, on Linux, the `Exec` of
/// the installed `diskatlas.desktop`.
pub fn find() -> Option<PathBuf> {
    if let Some(program) = std::env::var_os(PROGRAM_ENV).filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(program));
    }
    installed()
        .or_else(|| on_path(std::env::var_os("PATH")))
        .or_else(from_desktop_file)
}

/// The first `PATH` entry holding the program.
fn on_path(path: Option<OsString>) -> Option<PathBuf> {
    std::env::split_paths(&path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(PROGRAM))
        .find(|candidate| candidate.is_file())
}

#[cfg(windows)]
fn installed() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskAtlas";
    const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\disk-atlas.exe";
    let hives = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].map(RegKey::predef);
    let from_uninstall = hives.iter().find_map(|hive| {
        let dir: String = hive
            .open_subkey(UNINSTALL)
            .ok()?
            .get_value("InstallLocation")
            .ok()?;
        Some(std::path::Path::new(dir.trim_matches('"')).join(PROGRAM))
    });
    let from_app_paths = || {
        hives.iter().find_map(|hive| {
            let exe: String = hive.open_subkey(APP_PATHS).ok()?.get_value("").ok()?;
            Some(PathBuf::from(exe.trim_matches('"')))
        })
    };
    from_uninstall
        .filter(|exe| exe.is_file())
        .or_else(|| from_app_paths().filter(|exe| exe.is_file()))
}

#[cfg(target_os = "macos")]
fn installed() -> Option<PathBuf> {
    let in_bundle = |app: &std::path::Path| app.join("Contents").join("MacOS").join(PROGRAM);
    let query = format!("kMDItemCFBundleIdentifier == '{}'", crate::MACOS_BUNDLE_ID);
    let found = std::process::Command::new("/usr/bin/mdfind")
        .arg(query)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|line| in_bundle(std::path::Path::new(line.trim())))
                .find(|exe| exe.is_file())
        });
    let home = std::env::var_os("HOME").map(PathBuf::from);
    found.or_else(|| {
        [
            Some(PathBuf::from("/Applications")),
            home.map(|h| h.join("Applications")),
        ]
        .into_iter()
        .flatten()
        .map(|dir| in_bundle(&dir.join("Disk Atlas.app")))
        .find(|exe| exe.is_file())
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn installed() -> Option<PathBuf> {
    None
}

#[cfg(not(any(windows, target_os = "macos")))]
fn from_desktop_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join(".local/share")));
    let data_dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    data_home
        .into_iter()
        .chain(std::env::split_paths(&data_dirs))
        .map(|dir| dir.join("applications").join("diskatlas.desktop"))
        .filter_map(|file| std::fs::read(file).ok())
        .filter_map(|bytes| exec_program(&String::from_utf8_lossy(&bytes)))
        .find(|exe| exe.is_file())
}

#[cfg(any(windows, target_os = "macos"))]
fn from_desktop_file() -> Option<PathBuf> {
    None
}

/// The program of a desktop entry's `Exec` line: its first word, when it is an absolute path to
/// a file called `disk-atlas` (not a launcher such as `flatpak run`, which takes other
/// arguments).
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn exec_program(desktop: &str) -> Option<PathBuf> {
    let mut in_entry = false;
    for line in desktop.lines().take(1000) {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        let Some(value) = line.strip_prefix("Exec").map(str::trim_start) else {
            continue;
        };
        let Some(value) = value.strip_prefix('=') else {
            continue;
        };
        if !in_entry {
            continue;
        }
        let value = value.trim();
        let word = match value.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next()?,
            None => value.split_whitespace().next()?,
        };
        let path = PathBuf::from(word);
        let named_right = path.file_name().is_some_and(|name| name == "disk-atlas");
        // Desktop entries are Unix files: an absolute path starts with `/`.
        return (word.starts_with('/') && named_right).then_some(path);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exec_line_gives_the_program() {
        let entry = "[Desktop Entry]\nName=Disk Atlas\nExec=/opt/disk-atlas/disk-atlas %F\n";
        assert_eq!(
            exec_program(entry),
            Some(PathBuf::from("/opt/disk-atlas/disk-atlas"))
        );
        let quoted = "[Desktop Entry]\nExec = \"/opt/Disk Atlas/disk-atlas\" %F\n";
        assert_eq!(
            exec_program(quoted),
            Some(PathBuf::from("/opt/Disk Atlas/disk-atlas"))
        );
    }

    #[test]
    fn launchers_relative_names_and_other_groups_are_not_taken() {
        for entry in [
            "[Desktop Entry]\nExec=flatpak run com.example.DiskAtlas\n",
            "[Desktop Entry]\nExec=disk-atlas %F\n",
            "[Desktop Action new]\nExec=/usr/bin/disk-atlas --new-window\n",
            "[Desktop Entry]\nExecutable=/usr/bin/disk-atlas\n",
            "[Desktop Entry]\nExec=\"\n",
            "",
        ] {
            assert_eq!(exec_program(entry), None, "{entry:?}");
        }
    }

    #[test]
    fn a_relative_path_entry_is_skipped() {
        assert_eq!(on_path(Some(OsString::from("relative"))), None);
        assert_eq!(on_path(None), None);
    }
}
