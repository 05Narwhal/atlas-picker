# Changelog

## 26.1.0-a

First release.

- `Dialog::open_file`, `open_files`, `save_file` and `folder`, with title, start folder, default name, filters, starting filter, owner window and `allow_disks`; `pick()` and `pick_async()`.
- Finds Disk Atlas on Windows (installer entries, App Paths, `PATH`), macOS (bundle id, `/Applications`) and Linux (`PATH`, `diskatlas.desktop`), or through `ATLAS_PICKER_PROGRAM`.
- `status()` and `is_available()` through `disk-atlas --pick status`.
- Feature `native-fallback` (default): the system dialog through `rfd` when Disk Atlas is missing, too old or turned off for other apps.
