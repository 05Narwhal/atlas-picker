// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Show Disk Atlas as your app's file dialog.
//!
//! [Disk Atlas](https://disk-atlas.julianloy.com/docs) is a file explorer that also works as an
//! Open, Save or folder dialog for other programs (`disk-atlas --pick`). This crate finds the
//! installed Disk Atlas, starts its picker over your window and returns what the user chose. When
//! Disk Atlas is not installed, is too old, or the user turned the picker off for other apps in
//! its Settings, the system's own dialog is shown instead (feature `native-fallback`, on by
//! default).
//!
//! ```no_run
//! # fn main() -> Result<(), atlas_picker::Error> {
//! # let dir = std::env::temp_dir();
//! # struct W;
//! # impl raw_window_handle::HasWindowHandle for W {
//! #     fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
//! #         Err(raw_window_handle::HandleError::Unavailable)
//! #     }
//! # }
//! # let window_handle = &W;
//! let files = atlas_picker::Dialog::open_files()
//!     .title("Import photos").start_dir(dir).filter("Images", &["jpg", "png", "heic"]).multiple(true)
//!     .parent(window_handle)            // raw-window-handle, optional: the dialog stays above it
//!     .pick()?;                         // Ok(None) = cancelled
//! let file = atlas_picker::Dialog::save_file().default_name("export.zip").pick()?;
//! let dir  = atlas_picker::Dialog::folder().pick()?;
//! atlas_picker::is_available();         // Disk Atlas installed and picker enabled
//! # let _ = (files, file, dir);
//! # Ok(())
//! # }
//! ```
//!
//! The calls block until the user answers; [`Dialog::pick_async`] runs one on a thread of its own
//! and returns a future, with no async runtime needed (for a Tauri command, say).
//!
//! The command line, the answer and the exit codes are Disk Atlas's `docs/file-picker.md`.

#![deny(unsafe_code)]

mod answer;
mod asynch;
#[cfg(feature = "native-fallback")]
mod fallback;
mod locate;
mod run;

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub use asynch::PickFuture;
pub use locate::{PROGRAM_ENV, find};

/// The bundle identifier of Disk Atlas on macOS, which [`find`] asks LaunchServices for.
pub const MACOS_BUNDLE_ID: &str = "com.julianloy.diskatlas";

/// Most filters one dialog may have (Disk Atlas refuses more).
pub const MAX_FILTERS: usize = 32;
/// Most extensions one filter may have.
pub const MAX_EXTENSIONS: usize = 64;

/// What went wrong. A cancel is not an error: [`Dialog::pick`] gives `Ok(None)`.
#[derive(Debug)]
pub enum Error {
    /// Disk Atlas was not found and the crate was built without `native-fallback`.
    NotInstalled,
    /// The user turned Disk Atlas's picker off for other apps (exit code 3), and the crate was
    /// built without `native-fallback`.
    Disabled,
    /// An option given to the [`Dialog`] cannot be passed on (a filter label with `|`, an empty
    /// extension, too many filters, a default name with a path separator).
    InvalidOption(String),
    /// Disk Atlas refused the command line (exit code 2); its reason.
    BadArguments(String),
    /// Disk Atlas could not be started.
    Launch(std::io::Error),
    /// Disk Atlas ended without an answer: another exit code, or killed. Its standard error.
    Failed {
        /// The exit code, when there was one.
        code: Option<i32>,
        /// What it wrote on standard error, cut to a few kilobytes.
        stderr: String,
    },
    /// Disk Atlas said it picked, but its answer is not the contract's.
    BadAnswer(String),
    /// macOS shows the system dialog only from the main thread: the fallback of
    /// [`Dialog::pick_async`] cannot run there. Call [`Dialog::pick`] on the main thread instead.
    MainThreadOnly,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotInstalled => f.write_str("Disk Atlas is not installed"),
            Error::Disabled => {
                f.write_str("Disk Atlas's picker is turned off for other apps in its Settings")
            }
            Error::InvalidOption(why) => write!(f, "invalid dialog option: {why}"),
            Error::BadArguments(why) => write!(f, "Disk Atlas refused the request: {why}"),
            Error::Launch(error) => write!(f, "could not start Disk Atlas: {error}"),
            Error::Failed {
                code: Some(code),
                stderr,
            } => {
                write!(f, "Disk Atlas ended with exit code {code}: {stderr}")
            }
            Error::Failed { code: None, stderr } => {
                write!(f, "Disk Atlas ended without an exit code: {stderr}")
            }
            Error::BadAnswer(why) => write!(f, "Disk Atlas's answer is not understood: {why}"),
            Error::MainThreadOnly => {
                f.write_str("the system dialog can only be shown from the main thread on macOS")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Launch(error) => Some(error),
            _ => None,
        }
    }
}

/// This crate's result.
pub type Result<T> = std::result::Result<T, Error>;

/// Which dialog answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Disk Atlas's picker.
    DiskAtlas,
    /// The system's dialog (`native-fallback`).
    System,
}

/// What the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    /// Absolute paths: one for an open of one file, a save and a folder, one or more for
    /// [`Dialog::open_files`] with [`Dialog::multiple`]. A save's file need not exist.
    pub paths: Vec<PathBuf>,
    /// The index of the filter chosen, counting from 0 (0 when none was given). The system
    /// dialog does not say which one the user ended on: there it is the starting filter.
    pub filter: usize,
    /// Which dialog answered.
    pub source: Source,
}

impl Picked {
    /// The first (for most dialogs the only) path.
    pub fn path(&self) -> &Path {
        // Never empty: both the answer's parser and the fallback refuse an empty list.
        self.paths.first().map_or(Path::new(""), PathBuf::as_path)
    }

    /// The first path, owned.
    pub fn into_path(self) -> PathBuf {
        self.paths.into_iter().next().unwrap_or_default()
    }
}

/// The kind of dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Open,
    OpenMultiple,
    Save,
    Folder,
}

impl Mode {
    pub(crate) fn arg(self) -> &'static str {
        match self {
            Mode::Open => "open",
            Mode::OpenMultiple => "open-multiple",
            Mode::Save => "save",
            Mode::Folder => "folder",
        }
    }
}

/// One file filter: a label and the extensions it lets through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Filter {
    pub(crate) label: String,
    /// Without the dot; `*` for every file.
    pub(crate) extensions: Vec<String>,
}

/// The caller's window, as the number Disk Atlas takes (`--parent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parent {
    /// A Windows `HWND`.
    Win32(isize),
    /// An X11 window id.
    X11(u64),
}

impl Parent {
    // An Xlib window is a C `unsigned long`: 64 bits on Linux, 32 on Windows.
    #[allow(clippy::useless_conversion)]
    fn of(raw: RawWindowHandle) -> Option<Parent> {
        match raw {
            RawWindowHandle::Win32(handle) => Some(Parent::Win32(handle.hwnd.get())),
            RawWindowHandle::Xlib(handle) => Some(Parent::X11(u64::from(handle.window))),
            RawWindowHandle::Xcb(handle) => Some(Parent::X11(u64::from(handle.window.get()))),
            // Disk Atlas takes no other kind of window (it ignores `--parent` off Windows anyway).
            _ => None,
        }
    }

    /// The `--parent` value: the handle's bits, as an unsigned number.
    pub(crate) fn id(self) -> u64 {
        match self {
            // An HWND is a pointer-sized value; its bits are the window's number.
            Parent::Win32(hwnd) => hwnd as usize as u64,
            Parent::X11(id) => id,
        }
    }
}

/// An open, save or folder dialog, set up with the builder methods and shown with
/// [`Dialog::pick`].
#[derive(Debug, Clone)]
#[must_use = "a dialog is shown by pick() or pick_async()"]
pub struct Dialog {
    pub(crate) mode: Mode,
    pub(crate) title: Option<String>,
    pub(crate) start_dir: Option<PathBuf>,
    pub(crate) default_name: Option<String>,
    pub(crate) filters: Vec<Filter>,
    pub(crate) filter_index: usize,
    pub(crate) parent: Option<Parent>,
    pub(crate) allow_disks: bool,
    pub(crate) program: Option<PathBuf>,
    /// A problem found while building, reported by `pick`.
    pub(crate) invalid: Option<String>,
}

impl Dialog {
    fn new(mode: Mode) -> Dialog {
        Dialog {
            mode,
            title: None,
            start_dir: None,
            default_name: None,
            filters: Vec::new(),
            filter_index: 0,
            parent: None,
            allow_disks: false,
            program: None,
            invalid: None,
        }
    }

    /// Asks for one existing file.
    pub fn open_file() -> Dialog {
        Dialog::new(Mode::Open)
    }

    /// Asks for existing files: one, or several with [`Dialog::multiple`]`(true)`.
    pub fn open_files() -> Dialog {
        Dialog::new(Mode::Open)
    }

    /// Asks for a file name to save under; the caller writes the file.
    pub fn save_file() -> Dialog {
        Dialog::new(Mode::Save)
    }

    /// Asks for one existing folder.
    pub fn folder() -> Dialog {
        Dialog::new(Mode::Folder)
    }

    /// Whether an open dialog lets the user choose several files. No effect on a save or folder
    /// dialog.
    pub fn multiple(mut self, multiple: bool) -> Dialog {
        self.mode = match (self.mode, multiple) {
            (Mode::Open | Mode::OpenMultiple, true) => Mode::OpenMultiple,
            (Mode::Open | Mode::OpenMultiple, false) => Mode::Open,
            (other, _) => other,
        };
        self
    }

    /// The window title. Default: "Open", "Save as" or "Select folder".
    pub fn title(mut self, title: impl Into<String>) -> Dialog {
        self.title = Some(title.into());
        self
    }

    /// The folder to start in. Ignored by Disk Atlas when it does not exist.
    pub fn start_dir(mut self, dir: impl AsRef<Path>) -> Dialog {
        self.start_dir = Some(dir.as_ref().to_path_buf());
        self
    }

    /// The suggested file name of a save dialog: a name, not a path.
    pub fn default_name(mut self, name: impl Into<String>) -> Dialog {
        let name = name.into();
        if name.contains(['/', '\\']) {
            self.invalid
                .get_or_insert_with(|| format!("default name \"{name}\" is a path"));
        }
        self.default_name = Some(name);
        self
    }

    /// Adds a filter: a label and the extensions it shows, without the dot (`"png"`), or `"*"`
    /// for every file. The first filter is chosen at start unless [`Dialog::filter_index`]
    /// names another. Files that match no filter are dimmed in Disk Atlas and cannot be picked.
    pub fn filter(mut self, label: impl Into<String>, extensions: &[&str]) -> Dialog {
        let label = label.into();
        let extensions: Vec<String> = extensions
            .iter()
            .map(|ext| ext.trim().trim_start_matches("*.").trim_start_matches('.'))
            .map(str::to_owned)
            .collect();
        let problem = if label.contains('|') {
            Some(format!("filter label \"{label}\" contains |"))
        } else if extensions.is_empty() {
            Some(format!("filter \"{label}\" has no extension"))
        } else if extensions.len() > MAX_EXTENSIONS {
            Some(format!(
                "filter \"{label}\" has more than {MAX_EXTENSIONS} extensions"
            ))
        } else if extensions
            .iter()
            .any(|ext| ext.is_empty() || ext.contains([';', '|']) || ext.len() > 250)
        {
            Some(format!(
                "filter \"{label}\" has an empty or invalid extension"
            ))
        } else if self.filters.len() >= MAX_FILTERS {
            Some(format!("more than {MAX_FILTERS} filters"))
        } else {
            None
        };
        match problem {
            Some(problem) => {
                self.invalid.get_or_insert(problem);
            }
            None => self.filters.push(Filter { label, extensions }),
        }
        self
    }

    /// The filter chosen at start, counting from 0. A number past the end means 0.
    pub fn filter_index(mut self, index: usize) -> Dialog {
        self.filter_index = index;
        self
    }

    /// The caller's window: the dialog stays above it and opens centred over it. Windows
    /// (Win32) and X11 windows are passed on; other kinds are ignored.
    pub fn parent<W: HasWindowHandle + ?Sized>(self, window: &W) -> Dialog {
        match window.window_handle() {
            Ok(handle) => self.parent_raw(handle.as_raw()),
            Err(_) => self,
        }
    }

    /// [`Dialog::parent`] from a raw handle. Only the handle's number is kept.
    pub fn parent_raw(mut self, handle: RawWindowHandle) -> Dialog {
        self.parent = Parent::of(handle);
        self
    }

    /// Lets the user pick files inside disks and disk images Disk Atlas opens (open dialogs
    /// only). Those files are copied out to a folder in the system's temporary folder and the
    /// copies' paths are returned; the caller owns them and deletes them when done.
    pub fn allow_disks(mut self, allow: bool) -> Dialog {
        self.allow_disks = allow;
        self
    }

    /// Runs this Disk Atlas program instead of looking for the installed one.
    pub fn program(mut self, program: impl Into<PathBuf>) -> Dialog {
        self.program = Some(program.into());
        self
    }

    /// The arguments after the program name.
    pub(crate) fn args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["--pick".into(), self.mode.arg().into()];
        if let Some(title) = &self.title {
            args.extend(["--title".into(), title.into()]);
        }
        if let Some(dir) = &self.start_dir {
            args.extend(["--start".into(), dir.into()]);
        }
        if let (Mode::Save, Some(name)) = (self.mode, &self.default_name) {
            args.extend(["--name".into(), name.into()]);
        }
        for filter in &self.filters {
            let patterns: Vec<String> = filter
                .extensions
                .iter()
                .map(|ext| {
                    if ext == "*" {
                        "*".to_owned()
                    } else {
                        format!("*.{ext}")
                    }
                })
                .collect();
            args.extend([
                "--filter".into(),
                format!("{}|{}", filter.label, patterns.join(";")).into(),
            ]);
        }
        if self.filter_index > 0 {
            args.extend([
                "--filter-index".into(),
                self.filter_index.to_string().into(),
            ]);
        }
        if let Some(parent) = self.parent {
            args.extend(["--parent".into(), parent.id().to_string().into()]);
        }
        if self.allow_disks && matches!(self.mode, Mode::Open | Mode::OpenMultiple) {
            args.push("--allow-disks".into());
        }
        args
    }

    /// Shows the dialog and waits for the user. `Ok(None)` when they cancelled.
    pub fn pick(self) -> Result<Option<Picked>> {
        self.pick_on(true)
    }

    /// [`Dialog::pick`] on a thread of its own; the future resolves when the user answers. No
    /// async runtime is needed. On macOS the system-dialog fallback cannot run off the main
    /// thread and gives [`Error::MainThreadOnly`]; Disk Atlas's picker works from any thread.
    pub fn pick_async(self) -> PickFuture {
        asynch::spawn(move || self.pick_on(false))
    }

    fn pick_on(self, main_thread: bool) -> Result<Option<Picked>> {
        self.pick_or(|dialog, why| dialog.fall_back(why, main_thread))
    }

    /// For this crate's tests: [`Dialog::pick`] with `fallback` called in place of the system
    /// dialog, with the reason Disk Atlas could not answer.
    #[doc(hidden)]
    pub fn pick_with_fallback(
        self,
        fallback: impl FnOnce(&Dialog, &Error) -> Option<Picked>,
    ) -> Result<Option<Picked>> {
        self.pick_or(|dialog, why| Ok(fallback(&dialog, &why)))
    }

    fn pick_or(
        self,
        fallback: impl FnOnce(Dialog, Error) -> Result<Option<Picked>>,
    ) -> Result<Option<Picked>> {
        if let Some(why) = &self.invalid {
            return Err(Error::InvalidOption(why.clone()));
        }
        let program = self.program.clone().or_else(find);
        let outcome = match program {
            Some(program) => run::pick(&program, &self.args(), self.mode),
            None => run::Outcome::Unavailable(Error::NotInstalled),
        };
        match outcome {
            run::Outcome::Done(result) => result,
            run::Outcome::Unavailable(error) => fallback(self, error),
        }
    }

    #[cfg(feature = "native-fallback")]
    fn fall_back(self, _why: Error, main_thread: bool) -> Result<Option<Picked>> {
        if cfg!(target_os = "macos") && !main_thread {
            return Err(Error::MainThreadOnly);
        }
        Ok(fallback::pick(&self))
    }

    #[cfg(not(feature = "native-fallback"))]
    fn fall_back(self, why: Error, _main_thread: bool) -> Result<Option<Picked>> {
        Err(why)
    }
}

/// What `disk-atlas --pick status` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The Disk Atlas program asked.
    pub program: PathBuf,
    /// Its version.
    pub version: String,
    /// Whether the user lets other apps use it as their file dialog.
    pub enabled: bool,
}

/// Asks the installed Disk Atlas (or the one [`PROGRAM_ENV`] names) about its picker. `None`
/// when it is not installed, or too old to answer.
pub fn status() -> Option<Status> {
    let program = find()?;
    run::status(&program)
}

/// True when Disk Atlas is installed, new enough, and the user lets other apps use its picker:
/// [`Dialog::pick`] will then show Disk Atlas, not the system's dialog.
pub fn is_available() -> bool {
    status().is_some_and(|status| status.enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(dialog: &Dialog) -> Vec<String> {
        dialog
            .args()
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
    }

    #[test]
    fn the_command_line_carries_every_option() {
        let dialog = Dialog::open_files()
            .title("Import photos")
            .start_dir("/photos")
            .filter("Images", &["jpg", ".png", "*.heic"])
            .filter("All files", &["*"])
            .filter_index(1)
            .multiple(true)
            .parent_raw(RawWindowHandle::Win32(
                raw_window_handle::Win32WindowHandle::new(
                    std::num::NonZeroIsize::new(0x1234).unwrap(),
                ),
            ))
            .allow_disks(true);
        assert_eq!(
            strings(&dialog),
            [
                "--pick",
                "open-multiple",
                "--title",
                "Import photos",
                "--start",
                "/photos",
                "--filter",
                "Images|*.jpg;*.png;*.heic",
                "--filter",
                "All files|*",
                "--filter-index",
                "1",
                "--parent",
                "4660",
                "--allow-disks",
            ]
        );
    }

    #[test]
    fn options_that_do_not_apply_are_left_out() {
        let save = Dialog::save_file()
            .default_name("export.zip")
            .allow_disks(true)
            .multiple(true);
        assert_eq!(strings(&save), ["--pick", "save", "--name", "export.zip"]);
        let folder = Dialog::folder().default_name("x");
        assert_eq!(strings(&folder), ["--pick", "folder"]);
        assert_eq!(
            strings(&Dialog::open_files().multiple(false)),
            ["--pick", "open"]
        );
    }

    #[test]
    fn a_negative_hwnd_keeps_its_bits() {
        assert_eq!(Parent::Win32(-2).id(), u64::MAX - 1);
    }

    #[test]
    fn bad_options_are_refused_before_anything_starts() {
        let cases = [
            Dialog::open_file().filter("a|b", &["x"]),
            Dialog::open_file().filter("a", &[]),
            Dialog::open_file().filter("a", &["x;y"]),
            Dialog::open_file().filter("a", &[""]),
            Dialog::save_file().default_name("dir/name"),
        ];
        for dialog in cases {
            assert!(matches!(
                dialog.program("/nonexistent").pick(),
                Err(Error::InvalidOption(_))
            ));
        }
        let mut many = Dialog::open_file();
        for n in 0..=MAX_FILTERS {
            many = many.filter(format!("f{n}"), &["x"]);
        }
        assert!(matches!(many.pick(), Err(Error::InvalidOption(_))));
    }
}
