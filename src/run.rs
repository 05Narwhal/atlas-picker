// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Running `disk-atlas --pick` and reading its answer.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Error, Mode, Picked, Source, Status, answer};

/// Most bytes of standard output read: a pick of many files is well under it.
const MAX_STDOUT: u64 = 16 << 20;
/// Most bytes of standard error kept for an error message.
const MAX_STDERR: u64 = 4 << 10;
/// How long `--pick status` may take. It opens no window; a program that does not answer in
/// this time is not a Disk Atlas that knows the question.
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);

/// The user cancelled.
const EXIT_CANCELLED: i32 = 1;
/// Disk Atlas refused the command line.
const EXIT_BAD_ARGUMENTS: i32 = 2;
/// The user turned the picker off for other apps.
const EXIT_DISABLED: i32 = 3;

/// How a pick through Disk Atlas ended.
pub(crate) enum Outcome {
    /// Disk Atlas answered: the user's choice, a cancel, or an error to report as it is.
    Done(Result<Option<Picked>, Error>),
    /// Disk Atlas cannot show the picker (missing, or turned off): the fallback may.
    Unavailable(Error),
}

/// Runs one pick and waits for it.
pub(crate) fn pick(program: &Path, args: &[OsString], mode: Mode) -> Outcome {
    let child = match spawn(program, args) {
        Ok(child) => child,
        // The registry or PATH named a program that is gone: as if not installed.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Outcome::Unavailable(Error::NotInstalled);
        }
        Err(error) => return Outcome::Done(Err(Error::Launch(error))),
    };
    let ended = match collect(child, None) {
        Ok(ended) => ended,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            return Outcome::Done(Err(Error::BadAnswer(error.to_string())));
        }
        Err(error) => return Outcome::Done(Err(Error::Launch(error))),
    };
    match ended.status.code() {
        Some(0) => Outcome::Done(
            answer::parse_pick(&ended.stdout, mode)
                .map(|(paths, filter)| {
                    Some(Picked {
                        paths,
                        filter,
                        source: Source::DiskAtlas,
                    })
                })
                .map_err(Error::BadAnswer),
        ),
        Some(EXIT_CANCELLED) => Outcome::Done(Ok(None)),
        Some(EXIT_BAD_ARGUMENTS) => Outcome::Done(Err(Error::BadArguments(ended.stderr))),
        Some(EXIT_DISABLED) => Outcome::Unavailable(Error::Disabled),
        code => Outcome::Done(Err(Error::Failed {
            code,
            stderr: ended.stderr,
        })),
    }
}

/// Runs `--pick status`. `None` for anything but a well-formed answer in time.
pub(crate) fn status(program: &Path) -> Option<Status> {
    let child = spawn(program, &["--pick".into(), "status".into()]).ok()?;
    let ended = collect(child, Some(STATUS_TIMEOUT)).ok()?;
    if ended.status.code() != Some(0) {
        return None;
    }
    let (version, enabled) = answer::parse_status(&ended.stdout).ok()?;
    Some(Status {
        program: program.to_path_buf(),
        version,
        enabled,
    })
}

fn spawn(program: &Path, args: &[OsString]) -> io::Result<Child> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// What a finished child left.
struct Ended {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: String,
}

/// Reads both pipes at once (a child that fills one while the other is read would otherwise
/// wait forever), each up to its cap and then drained, and waits for the exit. With a timeout,
/// a child still running past it is killed and the read is an error.
fn collect(mut child: Child, timeout: Option<Duration>) -> io::Result<Ended> {
    let stderr = child.stderr.take().map(|pipe| {
        thread::spawn(move || {
            let mut kept = Vec::new();
            read_capped(pipe, MAX_STDERR, &mut kept);
            String::from_utf8_lossy(&kept).trim().to_owned()
        })
    });
    let stdout = child.stdout.take().map(|pipe| {
        thread::spawn(move || {
            let mut kept = Vec::new();
            let whole = read_capped(pipe, MAX_STDOUT, &mut kept);
            (kept, whole)
        })
    });
    let status = match timeout {
        None => child.wait()?,
        Some(timeout) => wait_until(&mut child, Instant::now() + timeout)?,
    };
    let (stdout, whole) = stdout
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    let stderr = stderr
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    if !whole {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the answer is longer than any pick",
        ));
    }
    Ok(Ended {
        status,
        stdout,
        stderr,
    })
}

/// Waits for `child` until `deadline`; past it the child is killed.
fn wait_until(child: &mut Child, deadline: Instant) -> io::Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            child.kill().ok();
            child.wait().ok();
            return Err(io::Error::new(io::ErrorKind::TimedOut, "no answer in time"));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Reads `pipe` into `kept` up to `cap` bytes, then throws the rest away so the writer is never
/// blocked. True when everything fit.
fn read_capped(pipe: impl Read, cap: u64, kept: &mut Vec<u8>) -> bool {
    let mut pipe = pipe;
    if (&mut pipe).take(cap).read_to_end(kept).is_err() {
        return false;
    }
    matches!(io::copy(&mut pipe, &mut io::sink()), Ok(0))
}
