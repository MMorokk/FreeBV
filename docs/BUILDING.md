# Building FreeBV from source

This page is for developers. To just use FreeBV, download it from the
[Releases page](https://github.com/MMorokk/FreeBV/releases) instead; see
[INSTALL.md](INSTALL.md).

## Build and run

You need [Rust](https://rustup.rs) 1.95 or newer for the viewer and
`freebv-pdf`; the other library crates build with 1.80.

```sh
cargo build --release
cargo test
cargo run --release -p freebv-app -- path/to/board.brd [schematic.pdf]
```

On NixOS, `nix develop` (or `nix-shell`) gives a shell with the toolchain and
run-time libraries. See [NIX.md](NIX.md).

On Linux the window uses Wayland or X11 at run time and needs no extra
packages to build. It runs natively on Wayland whenever `WAYLAND_DISPLAY` is
set (drawing its own title bar where the compositor doesn't, as on GNOME)
and falls back to X11 otherwise. To force X11/XWayland, start it with
`FREEBV_WINDOW_SYSTEM=x11` or `env -u WAYLAND_DISPLAY freebv`.

Try the parsers on a file:

```sh
cargo run -p freebv-app -- info path/to/board.brd
cargo run -p freebv-app -- convert path/to/board.cad out.bvr
```

## pdfium (for schematics)

The schematic pane renders PDFs with
[pdfium](https://pdfium.googlesource.com/pdfium/) (BSD-3-Clause /
Apache-2.0), loaded at run time. Release packages include it. For a source
build, fetch a prebuilt copy:

```sh
scripts/fetch-pdfium.sh target/release   # next to the freebv executable
```

The script pins a pdfium release (`chromium/8193`); set `PDFIUM_RELEASE` to
use another.

FreeBV looks for the library in `FREEBV_PDFIUM` (the file or its folder),
next to the executable, in `../lib` and `../Frameworks` beside it, in the
current folder, and then on the system library path. Without it the board
viewer works as usual and the pane says what is missing. Schematic tests
skip without pdfium, unless `FREEBV_REQUIRE_PDFIUM` is set (CI sets it).

## Tests and screenshots

Sample-board tests read from `tests/fixtures/`, or from the folder in the
`FREEBV_FIXTURES` environment variable. They skip when the files are
missing. Every fixture is openly licensed; `tests/fixtures/SOURCES.md`
records where each came from. Never add vendor boardview files that are
not yours to share.

Screenshots of the whole UI on the sample boards, drawn on the CPU (no GPU
or display needed):

```sh
FREEBV_SHOT_DIR=/tmp/shots cargo test -p freebv-app --release app::shots::shots -- --ignored
```

## Code layout

| Crate | Purpose |
|---|---|
| `freebv-core` | Format-independent board model: parts, pins, nets, outline, sides, test points, net tracing |
| `freebv-formats` | One parser per file format, format detection, BVR3 export |
| `freebv-pdf` | PDF schematics: rendering and text with positions (pdfium), name search with fallbacks, Part Find |
| `freebv-store` | Per-board notes and readings, repair jobs, library index, diagnostic guides |
| `freebv-obd` | OpenBoardData client (placeholder) |
| `freebv-app` | The viewer (egui/eframe on wgpu), plus the `info` and `convert` commands |

All coordinates in the board model are mils (thousandths of an inch).

## Environment variables

| Variable | Effect |
|---|---|
| `FREEBV_DATA_DIR` | Folder for notes, jobs, library, guides and crash reports |
| `FREEBV_PDFIUM` | Where to find the pdfium library |
| `FREEBV_WINDOW_SYSTEM=x11` | Use X11/XWayland on Linux |
| `FREEBV_NO_UPDATE_CHECK` | Skip the update check on start |
| `FREEBV_GITHUB_TOKEN` / `GITHUB_TOKEN` | Sent with update checks, if set |
| `FREEBV_PERF_LOG` | Print startup marks and frame times (see [PERFORMANCE.md](PERFORMANCE.md)) |
| `FREEBV_PACKAGED` (build time) | Marks a distribution package: updates only notify |

## File associations from the command line

Installers can register FreeBV with `freebv --register-file-types [--pdf]
[ext...]` and undo it with `freebv --unregister-file-types`. On Linux this
writes a desktop entry, a MIME package and `~/.config/mimeapps.list` (for
an AppImage it points at the AppImage). On Windows it writes
`HKEY_CURRENT_USER\Software\Classes`; Windows keeps the PDF default for the
user to pick, so FreeBV opens the Default apps page for that. On macOS
FreeBV.app declares the types in its Info.plist and Launch Services is told
to use it.

## Clean-room policy

FreeBV is written from scratch. File formats are implemented from open
documentation, sample files and the layout descriptions in other open
source parsers (OpenBoardView, MIT). No code or assets come from FlexBV or
any other closed-source viewer, and no binaries are decompiled.
Contributions must follow the same rule.
