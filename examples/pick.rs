// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! A tiny program that asks for files with Disk Atlas's picker over its own window.
//!
//! ```text
//! cargo run --example pick -- [open | open-files | save | folder]
//! ```
//!
//! On Windows it opens a plain window and shows the picker owned by it; elsewhere it asks
//! without a window. The answer is printed.

#![allow(clippy::print_stdout)]

use atlas_picker::Dialog;

fn dialog(kind: &str) -> Dialog {
    match kind {
        "open-files" => Dialog::open_files()
            .title("Import photos")
            .filter("Images", &["jpg", "png", "heic"])
            .filter("All files", &["*"])
            .multiple(true),
        "save" => Dialog::save_file()
            .title("Export")
            .default_name("export.zip")
            .filter("Zip archives", &["zip"]),
        "folder" => Dialog::folder().title("Choose a folder"),
        _ => Dialog::open_file().title("Open a file"),
    }
}

fn report(result: atlas_picker::Result<Option<atlas_picker::Picked>>) {
    match result {
        Ok(Some(picked)) => {
            println!("{:?} answered (filter {}):", picked.source, picked.filter);
            for path in &picked.paths {
                println!("  {}", path.display());
            }
        }
        Ok(None) => println!("cancelled"),
        Err(error) => println!("error: {error}"),
    }
}

#[cfg(not(windows))]
fn main() {
    let kind = std::env::args().nth(1).unwrap_or_default();
    println!("Disk Atlas available: {}", atlas_picker::is_available());
    report(dialog(&kind).pick());
}

#[cfg(windows)]
fn main() {
    win::run(&std::env::args().nth(1).unwrap_or_default());
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::num::NonZeroIsize;

    use raw_window_handle::{RawWindowHandle, Win32WindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, IDC_ARROW,
        LoadCursorW, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOW, ShowWindow,
        TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_DESTROY {
            // SAFETY: called on the window's own thread, as Windows requires.
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        // SAFETY: the arguments are the ones Windows passed to this window procedure.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    pub(super) fn run(kind: &str) {
        let class = wide("AtlasPickerExample");
        let title = wide("atlas-picker example");
        // SAFETY: plain Win32 window creation on this thread; every pointer passed points at a
        // live, NUL-terminated buffer of this function, and the class outlives the window.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1440,
                960,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            ShowWindow(hwnd, SW_SHOW);
            hwnd
        };
        let Some(id) = NonZeroIsize::new(hwnd as isize) else {
            println!("could not create the window");
            return;
        };
        // The pick blocks, so it runs on a thread while this one keeps the window responsive.
        let dialog = super::dialog(kind)
            .parent_raw(RawWindowHandle::Win32(Win32WindowHandle::new(id)));
        std::thread::spawn(move || {
            super::report(dialog.pick());
            // SAFETY: posting a message to a window by its number is allowed from any thread;
            // a window that has gone ignores it.
            unsafe { PostMessageW(id.get() as HWND, WM_CLOSE, 0, 0) };
        });
        let mut message = MSG {
            hwnd: std::ptr::null_mut(),
            message: 0,
            wParam: 0,
            lParam: 0,
            time: 0,
            pt: windows_sys::Win32::Foundation::POINT { x: 0, y: 0 },
        };
        // SAFETY: the standard message loop on the thread that owns the window.
        unsafe {
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
