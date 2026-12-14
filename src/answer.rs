// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Disk Atlas's answers on standard output, read strictly: the program could be anything that
//! happens to be called `disk-atlas`.

use std::path::PathBuf;

use serde_json::Value;

use crate::Mode;

/// Most paths one answer may carry.
const MAX_PATHS: usize = 100_000;

/// The one JSON line of a pick: its paths and the chosen filter.
pub(crate) fn parse_pick(stdout: &[u8], mode: Mode) -> Result<(Vec<PathBuf>, usize), String> {
    let object = one_object(stdout)?;
    let paths = object
        .get("paths")
        .and_then(Value::as_array)
        .ok_or("no \"paths\" list")?;
    if paths.is_empty() {
        return Err("\"paths\" is empty".into());
    }
    if paths.len() > MAX_PATHS {
        return Err("too many paths".into());
    }
    if mode != Mode::OpenMultiple && paths.len() != 1 {
        return Err(format!("{} paths for a single choice", paths.len()));
    }
    let paths = paths
        .iter()
        .map(|path| {
            let text = path.as_str().ok_or("a path is not a string")?;
            let path = PathBuf::from(text);
            if text.is_empty() || !is_absolute(text) {
                return Err(format!("\"{text}\" is not an absolute path"));
            }
            Ok(path)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let filter = match object.get("filter") {
        None => 0,
        Some(value) => value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("\"filter\" is not an index")?,
    };
    Ok((paths, filter))
}

/// The one JSON line of `--pick status`: the version and whether the picker is on.
pub(crate) fn parse_status(stdout: &[u8]) -> Result<(String, bool), String> {
    let object = one_object(stdout)?;
    let version = object
        .get("version")
        .and_then(Value::as_str)
        .ok_or("no \"version\"")?;
    let enabled = object
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or("no \"enabled\"")?;
    Ok((version.chars().take(64).collect(), enabled))
}

/// The answer as one JSON object, surrounding white space allowed. Keys this crate does not know
/// are ignored: a newer Disk Atlas may add some.
fn one_object(stdout: &[u8]) -> Result<serde_json::Map<String, Value>, String> {
    let text = std::str::from_utf8(stdout).map_err(|_| "the answer is not UTF-8")?;
    let text = text.trim();
    if text.is_empty() {
        return Err("no answer".into());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err("the answer is not a JSON object".into()),
        Err(error) => Err(format!("the answer is not JSON: {error}")),
    }
}

/// Absolute on the caller's system. A Windows path written by Disk Atlas on Windows starts with
/// a drive (`C:\`) or `\\`; elsewhere with `/`.
fn is_absolute(text: &str) -> bool {
    std::path::Path::new(text).is_absolute()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const ABS: &str = r"C:\\a\\b.txt";
    #[cfg(not(windows))]
    const ABS: &str = "/a/b.txt";

    fn pick(text: &str, mode: Mode) -> Result<(Vec<PathBuf>, usize), String> {
        parse_pick(text.as_bytes(), mode)
    }

    #[test]
    fn a_good_answer_is_read() {
        let line = format!("{{\"paths\":[\"{ABS}\"],\"filter\":2}}\n");
        let (paths, filter) = pick(&line, Mode::Open).unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].is_absolute());
        assert_eq!(filter, 2);
        let many = format!("{{\"paths\":[\"{ABS}\",\"{ABS}\"],\"filter\":0,\"later\":true}}");
        assert_eq!(pick(&many, Mode::OpenMultiple).unwrap().0.len(), 2);
    }

    #[test]
    fn hostile_answers_are_refused() {
        let two = format!("{{\"paths\":[\"{ABS}\",\"{ABS}\"],\"filter\":0}}");
        for bad in [
            "",
            "   \n",
            "[]",
            "null",
            "{\"paths\":[],\"filter\":0}",
            "{\"paths\":[\"relative.txt\"],\"filter\":0}",
            "{\"paths\":[\"\"],\"filter\":0}",
            "{\"paths\":[3],\"filter\":0}",
            "{\"paths\":\"x\",\"filter\":0}",
            "{\"filter\":0}",
            "{\"paths\":[\"/a\"],\"filter\":-1}",
            "{\"paths\":[\"/a\"],\"filter\":1.5}",
            "{\"paths\":[\"/a\"]",
            "{\"paths\":[\"/a\"]} trailing",
        ] {
            assert!(pick(bad, Mode::Open).is_err(), "{bad:?} was accepted");
        }
        assert!(pick(&two, Mode::Open).is_err());
        assert!(pick(&two, Mode::Save).is_err());
        assert!(parse_pick(b"\xff\xfe", Mode::Open).is_err());
    }

    #[test]
    fn status_is_read_and_checked() {
        assert_eq!(
            parse_status(b"{\"version\":\"26.1.0-beta\",\"enabled\":false}\n").unwrap(),
            ("26.1.0-beta".to_owned(), false)
        );
        for bad in [
            "{}",
            "{\"version\":1,\"enabled\":true}",
            "{\"version\":\"x\"}",
            "x",
        ] {
            assert!(parse_status(bad.as_bytes()).is_err());
        }
    }
}
