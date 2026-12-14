// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The system's dialog through `rfd`, when Disk Atlas cannot answer.

use std::path::PathBuf;

use rfd::FileDialog;

use crate::{Dialog, Mode, Picked, Source};

/// Shows the system dialog for `dialog`. `None` when the user cancelled.
pub(crate) fn pick(dialog: &Dialog) -> Option<Picked> {
    let mut native = FileDialog::new();
    if let Some(title) = &dialog.title {
        native = native.set_title(title);
    }
    if let Some(dir) = &dialog.start_dir {
        native = native.set_directory(dir);
    }
    if let (Mode::Save, Some(name)) = (dialog.mode, &dialog.default_name) {
        native = native.set_file_name(name);
    }
    if dialog.mode != Mode::Folder {
        // rfd has no starting filter: the chosen one goes first, the rest keep their order.
        let start = if dialog.filter_index < dialog.filters.len() {
            dialog.filter_index
        } else {
            0
        };
        let order = dialog.filters.get(start).into_iter().chain(
            dialog
                .filters
                .iter()
                .enumerate()
                .filter(|(at, _)| *at != start)
                .map(|(_, f)| f),
        );
        for filter in order {
            native = native.add_filter(&filter.label, &filter.extensions);
        }
    }
    if let Some(window) = dialog.parent.and_then(handle::Window::new) {
        native = native.set_parent(&window);
    }
    let paths: Vec<PathBuf> = match dialog.mode {
        Mode::Open => native.pick_file().into_iter().collect(),
        Mode::OpenMultiple => native.pick_files().unwrap_or_default(),
        Mode::Save => native.save_file().into_iter().collect(),
        Mode::Folder => native.pick_folder().into_iter().collect(),
    };
    if paths.is_empty() {
        return None;
    }
    let filter = if dialog.filter_index < dialog.filters.len() {
        dialog.filter_index
    } else {
        0
    };
    Some(Picked {
        paths,
        filter,
        source: Source::System,
    })
}

/// The caller's window rebuilt from its number for rfd, which takes a borrowed handle.
#[allow(unsafe_code)]
mod handle {
    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
        WindowHandle,
    };

    use crate::Parent;

    pub(super) struct Window(RawWindowHandle);

    impl Window {
        pub(super) fn new(parent: Parent) -> Option<Window> {
            match parent {
                #[cfg(windows)]
                Parent::Win32(hwnd) => Some(Window(RawWindowHandle::Win32(
                    raw_window_handle::Win32WindowHandle::new(std::num::NonZeroIsize::new(hwnd)?),
                ))),
                #[cfg(all(unix, not(target_os = "macos")))]
                Parent::X11(id) => Some(Window(RawWindowHandle::Xlib(
                    raw_window_handle::XlibWindowHandle::new(
                        std::os::raw::c_ulong::try_from(id).ok()?,
                    ),
                ))),
                #[allow(unreachable_patterns)]
                _ => None,
            }
        }
    }

    impl HasWindowHandle for Window {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: the handle is a window number the caller gave `Dialog::parent` (an HWND or
            // an X11 window id), not a pointer this process dereferences; rfd only hands it to
            // the system dialog as its owner, and the system rejects a number that is no longer
            // a window. It is borrowed for the length of the dialog call only.
            Ok(unsafe { WindowHandle::borrow_raw(self.0) })
        }
    }

    impl HasDisplayHandle for Window {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            match self.0 {
                RawWindowHandle::Win32(_) => Ok(DisplayHandle::windows()),
                RawWindowHandle::Xlib(_) => {
                    let raw = raw_window_handle::RawDisplayHandle::Xlib(
                        raw_window_handle::XlibDisplayHandle::new(None, 0),
                    );
                    // SAFETY: an Xlib display handle with no display pointer means "the default
                    // display"; nothing is dereferenced through it.
                    Ok(unsafe { DisplayHandle::borrow_raw(raw) })
                }
                _ => Err(HandleError::NotSupported),
            }
        }
    }
}
