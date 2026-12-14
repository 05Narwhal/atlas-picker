# atlas-picker

Show [Disk Atlas](https://disk-atlas.julianloy.com/docs) as your app's Open, Save and folder dialog, on Windows, macOS and Linux. When Disk Atlas is not installed, is too old, or the user turned it off for other apps in its Settings, the system's own dialog is shown instead.

## Quick start

```rust,no_run
# fn main() -> Result<(), atlas_picker::Error> {
let photos = atlas_picker::Dialog::open_files()
    .title("Import photos")
    .filter("Images", &["jpg", "png", "heic"])
    .multiple(true)
    .pick()?;                     // Ok(None): the user cancelled
if let Some(photos) = photos {
    for path in &photos.paths {
        println!("{}", path.display());
    }
}
let export = atlas_picker::Dialog::save_file().default_name("export.zip").pick()?;
let folder = atlas_picker::Dialog::folder().pick()?;
# let _ = (export, folder);
# Ok(())
# }
```

## What it does

| | |
|---|---|
| Dialogs | `open_file`, `open_files` (with `multiple(true)`), `save_file`, `folder` |
| Options | `title`, `start_dir`, `default_name` (save), `filter` (repeat for several; `"*"` for every file), `filter_index`, `parent`, `allow_disks` (pick files inside disks and disk images Disk Atlas opens; they are copied out to the temporary folder), `program` (a Disk Atlas of your choice) |
| Owner window | `parent(&window)` takes any `raw-window-handle` window. On Windows the picker is owned by it: it opens centred over it and stays above it |
| Answer | `Picked { paths, filter, source }`: absolute paths, the chosen filter's index, and whether Disk Atlas or the system answered |
| Blocking or not | `pick()` waits; `pick_async()` runs on a thread of its own and returns a future, with no async runtime needed |
| Is it there | `is_available()`; `status()` gives the version and whether the user lets other apps use it |

**Finding Disk Atlas.** The `ATLAS_PICKER_PROGRAM` environment variable first. Then on Windows the installer's entries (Apps & features, per user then for all users, then App Paths); on macOS the app bundle `com.julianloy.diskatlas` through Spotlight, then `/Applications` and `~/Applications`; then `PATH`; last, on Linux, the `Exec` of the installed `diskatlas.desktop`.

**Each pick is its own Disk Atlas window and process.** It never joins the user's open Disk Atlas window, so several dialogs can be open at once. The command line, the answer and the exit codes are in Disk Atlas's [`docs/file-picker.md`](https://github.com/05Narwhal/DiskAtlas/blob/main/docs/file-picker.md).

## Features

- `native-fallback` (default): the system dialog, through [`rfd`](https://crates.io/crates/rfd), when Disk Atlas cannot answer. Without it, `pick()` returns `Error::NotInstalled` or `Error::Disabled` instead. On macOS the system dialog must be shown from the main thread: `pick_async()` returns `Error::MainThreadOnly` there when it would need the fallback (Disk Atlas's own picker works from any thread). On Linux the system dialog comes through the xdg desktop portal; on a system with no portal running, rfd shows nothing and the pick reads as a cancel (`Ok(None)`).

## From a Tauri command

```rust,ignore
#[tauri::command]
async fn import_photos(window: tauri::WebviewWindow) -> Result<Vec<String>, String> {
    let picked = atlas_picker::Dialog::open_files()
        .title("Import photos")
        .filter("Images", &["jpg", "png", "heic"])
        .multiple(true)
        .parent(&window)
        .pick_async()
        .await
        .map_err(|error| error.to_string())?;
    Ok(picked
        .map(|picked| picked.paths.iter().map(|path| path.display().to_string()).collect())
        .unwrap_or_default())
}
```

An `async` Tauri command runs off the main thread, which is what `pick_async` wants; the window stays responsive while the user picks.

## The example

`cargo run --example pick -- open-files` opens a small window and shows the picker over it (`open`, `open-files`, `save` or `folder`).

Licence: MIT OR Apache-2.0.

## Install

```toml
[dependencies]
atlas-picker = "26.1.1-a"
```

Versions follow `26.MAJOR.MINOR-STAGE`: the year, the major and minor version, and a stage letter (`a` alpha, `b` beta, `s` stable). Cargo treats a stage suffix as a pre-release, so name the version exactly as above.

