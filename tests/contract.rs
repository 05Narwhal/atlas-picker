// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The crate against a fake `disk-atlas`: this test binary itself. Run with `FAKE_DISK_ATLAS`
//! set, its `main` behaves as Disk Atlas would in that case (`docs/file-picker.md`); run
//! without, it runs the cases, each pointing the crate at `current_exe()`.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use atlas_picker::{Dialog, Error, PROGRAM_ENV, Picked, Source};

const SCENARIO: &str = "FAKE_DISK_ATLAS";
const ARGS_FILE: &str = "FAKE_DISK_ATLAS_ARGS";

fn main() -> ExitCode {
    match std::env::var(SCENARIO) {
        Ok(scenario) => fake(&scenario),
        Err(_) => run_cases(),
    }
}

/// An absolute path on this system, JSON-escaped.
fn picked_path(name: &str) -> String {
    let path = std::env::temp_dir().join(name);
    path.display().to_string().replace('\\', "\\\\")
}

fn fake(scenario: &str) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(file) = std::env::var_os(ARGS_FILE).filter(|file| !file.is_empty()) {
        std::fs::write(file, args.join("\n")).unwrap();
    }
    let status = args == ["--pick", "status"];
    let mut out = std::io::stdout().lock();
    match (scenario, status) {
        ("on", true) => {
            writeln!(out, "{{\"version\":\"26.1.0-beta\",\"enabled\":true}}").unwrap();
            ExitCode::SUCCESS
        }
        ("off", true) => {
            writeln!(out, "{{\"version\":\"26.1.0-beta\",\"enabled\":false}}").unwrap();
            ExitCode::SUCCESS
        }
        ("old", true) => {
            eprintln!("disk-atlas: unknown mode \"status\" (open, open-multiple, save or folder)");
            ExitCode::from(2)
        }
        ("pick", _) => {
            let a = picked_path("a.png");
            writeln!(out, "{{\"paths\":[\"{a}\"],\"filter\":1}}").unwrap();
            ExitCode::SUCCESS
        }
        ("multi", _) => {
            let (a, b) = (picked_path("a.png"), picked_path("b ü.jpg"));
            writeln!(out, "{{\"paths\":[\"{a}\",\"{b}\"],\"filter\":0}}").unwrap();
            ExitCode::SUCCESS
        }
        ("cancel", _) => ExitCode::from(1),
        ("bad-args", _) => {
            eprintln!("disk-atlas: unknown argument \"--frob\"");
            ExitCode::from(2)
        }
        ("disabled", _) => {
            eprintln!("disk-atlas: turned off");
            ExitCode::from(3)
        }
        ("crash", _) => {
            eprintln!("boom");
            ExitCode::from(101)
        }
        ("garbage", _) => {
            writeln!(out, "this is not json").unwrap();
            ExitCode::SUCCESS
        }
        ("huge", _) => {
            let chunk = vec![b'x'; 1 << 20];
            for _ in 0..20 {
                if out.write_all(&chunk).is_err() {
                    break;
                }
            }
            ExitCode::SUCCESS
        }
        ("loud-stderr", _) => {
            // Far more than a pipe holds: the crate must drain it, or this never ends.
            let chunk = vec![b'e'; 1 << 20];
            let mut err = std::io::stderr().lock();
            for _ in 0..8 {
                err.write_all(&chunk).unwrap();
            }
            ExitCode::from(1)
        }
        _ => ExitCode::from(99),
    }
}

/// Points the crate at this binary as Disk Atlas, in `scenario`.
fn setup(scenario: &str) {
    set_env(PROGRAM_ENV, std::env::current_exe().unwrap().as_os_str());
    set_env(SCENARIO, scenario.as_ref());
}

#[allow(unsafe_code)]
fn set_env(key: &str, value: &std::ffi::OsStr) {
    // SAFETY: the cases run on the main thread one after another; no other thread reads the
    // environment while it changes (the crate reads it only inside the calls below).
    unsafe { std::env::set_var(key, value) };
}

fn fallback_none(_: &Dialog, _: &Error) -> Option<Picked> {
    panic!("the fallback was used")
}

type Case = (&'static str, fn());

fn run_cases() -> ExitCode {
    let cases: &[Case] = &[
        (
            "a pick returns the path and filter",
            a_pick_returns_the_path_and_filter,
        ),
        (
            "every option reaches disk-atlas",
            every_option_reaches_disk_atlas,
        ),
        (
            "several files come back in order",
            several_files_come_back_in_order,
        ),
        ("exit 1 is a cancel", exit_1_is_a_cancel),
        (
            "exit 2 is bad arguments without fallback",
            exit_2_is_bad_arguments,
        ),
        ("exit 3 falls back", exit_3_falls_back),
        (
            "other exit codes are failures",
            other_exit_codes_are_failures,
        ),
        (
            "a malformed answer is refused",
            a_malformed_answer_is_refused,
        ),
        (
            "an oversized answer is refused",
            an_oversized_answer_is_refused,
        ),
        (
            "a flood on stderr does not hang",
            a_flood_on_stderr_does_not_hang,
        ),
        ("a missing install falls back", a_missing_install_falls_back),
        (
            "a missing install without fallback",
            a_missing_install_without_fallback,
        ),
        ("status: on, off and too old", status_on_off_and_too_old),
        ("pick_async answers", pick_async_answers),
    ];
    let mut failed = 0;
    for (name, case) in cases {
        match std::panic::catch_unwind(case) {
            Ok(()) => println!("ok      {name}"),
            Err(_) => {
                println!("FAILED  {name}");
                failed += 1;
            }
        }
    }
    println!("{} passed, {failed} failed", cases.len() - failed);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn a_pick_returns_the_path_and_filter() {
    setup("pick");
    let picked = Dialog::open_file().pick().unwrap().unwrap();
    assert_eq!(picked.path(), std::env::temp_dir().join("a.png"));
    assert_eq!(picked.filter, 1);
    assert_eq!(picked.source, Source::DiskAtlas);
}

fn every_option_reaches_disk_atlas() {
    setup("pick");
    let file = std::env::temp_dir().join(format!("atlas-picker-args-{}", std::process::id()));
    set_env(ARGS_FILE, file.as_os_str());
    let start = std::env::temp_dir();
    let _ = Dialog::save_file()
        .title("Export \"all\"")
        .start_dir(&start)
        .default_name("export.zip")
        .filter("Zip", &["zip"])
        .filter("All files", &["*"])
        .filter_index(1)
        .pick_with_fallback(fallback_none)
        .unwrap();
    let seen = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(&file).ok();
    set_env(ARGS_FILE, "".as_ref());
    let seen: Vec<&str> = seen.lines().collect();
    let start = start.display().to_string();
    assert_eq!(
        seen,
        [
            "--pick",
            "save",
            "--title",
            "Export \"all\"",
            "--start",
            start.as_str(),
            "--name",
            "export.zip",
            "--filter",
            "Zip|*.zip",
            "--filter",
            "All files|*",
            "--filter-index",
            "1",
        ]
    );
}

fn several_files_come_back_in_order() {
    setup("multi");
    let picked = Dialog::open_files().multiple(true).pick().unwrap().unwrap();
    let names: Vec<_> = picked
        .paths
        .iter()
        .map(|p| p.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["a.png", "b ü.jpg"]);
    // A single choice with two paths is not the contract.
    assert!(matches!(
        Dialog::open_file().pick(),
        Err(Error::BadAnswer(_))
    ));
}

fn exit_1_is_a_cancel() {
    setup("cancel");
    assert!(matches!(
        Dialog::folder().pick_with_fallback(fallback_none),
        Ok(None)
    ));
}

fn exit_2_is_bad_arguments() {
    setup("bad-args");
    match Dialog::open_file().pick_with_fallback(fallback_none) {
        Err(Error::BadArguments(why)) => assert!(why.contains("--frob"), "{why}"),
        other => panic!("{other:?}"),
    }
}

fn exit_3_falls_back() {
    setup("disabled");
    let result = Dialog::open_file().pick_with_fallback(|_, why| {
        assert!(matches!(why, Error::Disabled));
        Some(Picked {
            paths: vec![PathBuf::from("x")],
            filter: 0,
            source: Source::System,
        })
    });
    assert_eq!(result.unwrap().unwrap().source, Source::System);
    if cfg!(not(feature = "native-fallback")) {
        assert!(matches!(Dialog::open_file().pick(), Err(Error::Disabled)));
    }
}

fn other_exit_codes_are_failures() {
    setup("crash");
    match Dialog::open_file().pick_with_fallback(fallback_none) {
        Err(Error::Failed {
            code: Some(101),
            stderr,
        }) => assert_eq!(stderr, "boom"),
        other => panic!("{other:?}"),
    }
}

fn a_malformed_answer_is_refused() {
    setup("garbage");
    assert!(matches!(
        Dialog::open_file().pick_with_fallback(fallback_none),
        Err(Error::BadAnswer(_))
    ));
}

fn an_oversized_answer_is_refused() {
    setup("huge");
    assert!(matches!(
        Dialog::open_file().pick_with_fallback(fallback_none),
        Err(Error::BadAnswer(_))
    ));
}

fn a_flood_on_stderr_does_not_hang() {
    setup("loud-stderr");
    assert!(matches!(
        Dialog::open_file().pick_with_fallback(fallback_none),
        Ok(None)
    ));
}

fn missing() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-disk-atlas")
}

fn a_missing_install_falls_back() {
    let mut reason = None;
    let result = Dialog::open_file()
        .program(missing())
        .pick_with_fallback(|_, why| {
            reason = Some(format!("{why}"));
            None
        });
    assert!(matches!(result, Ok(None)));
    assert_eq!(reason.as_deref(), Some("Disk Atlas is not installed"));
}

fn a_missing_install_without_fallback() {
    // Built without `native-fallback`, the public pick says so; with it, the system dialog would
    // open, which a test cannot answer, so that build checks the seam above instead.
    if cfg!(not(feature = "native-fallback")) {
        let result = Dialog::open_file().program(missing()).pick();
        assert!(matches!(result, Err(Error::NotInstalled)));
    }
}

fn status_on_off_and_too_old() {
    setup("on");
    let status = atlas_picker::status().unwrap();
    assert_eq!(status.version, "26.1.0-beta");
    assert!(status.enabled && atlas_picker::is_available());
    setup("off");
    assert!(!atlas_picker::status().unwrap().enabled);
    assert!(!atlas_picker::is_available());
    setup("old");
    assert_eq!(atlas_picker::status(), None);
    set_env(PROGRAM_ENV, missing().as_os_str());
    assert!(!atlas_picker::is_available());
}

fn pick_async_answers() {
    setup("pick");
    let future = Dialog::open_file().pick_async();
    let picked = block_on(future).unwrap().unwrap();
    assert_eq!(picked.filter, 1);
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        std::thread::park();
    }
}
