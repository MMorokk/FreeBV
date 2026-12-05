# FreeBV

FreeBV is a free and open source PCB boardview viewer for board-level repair,
written in Rust. It aims to match the feature set of commercial boardview
viewers, with every feature free. It runs on Linux and Windows first, with
macOS also supported.

> **Status: early development.** The board model, the first file parsers,
> the core viewer (egui on wgpu) and PDF schematic linking are in place.

## Supported formats

| Format | Extension | Read | Notes |
|---|---|---|---|
| Testlink BRD, plain and encoded | `.brd` | yes | |
| Testlink BRD2 (`BRDOUT:`) | `.brd` | yes | |
| Honhan BDV | `.bdv` | yes | needs real samples to confirm |
| Boardview Raw 1 and 3 | `.bvr` | yes | BVR3 can also be written |
| GenCAD 1.4 | `.cad` | yes | outline, parts, pins, nets, values |
| ASUS FZ | `.fz` | yes | encrypted files need a key you supply, see below |
| KiCad board (KiCad 4 and later) | `.kicad_pcb` | yes | pad shapes, vias, silkscreen, outline |
| Eagle board, XML (Eagle 6 and later) and binary (Eagle 3 to 5) | `.brd` | yes | pad shapes, vias, silkscreen, outline |
| PADS PowerPCB / Layout ASCII | `.asc` | yes | pad shapes, vias, decal outlines, board outline |
| HyperLynx BoardSim | `.hyp` | yes | pad shapes, vias, outline; lists only connected pins |
| IPC-2581 (B and C), plain or zipped | `.xml`, `.zip` | yes | pad shapes, vias, silkscreen, outline |
| Allegro ASCII extract (incl. Fabmaster style) | `.alg`, `.txt` | yes | pad shapes, vias, silkscreen, outline |
| EasyEDA Pro project | `.epro` | yes | pad shapes, vias, silkscreen, outline; first board of the project |
| XZZ PCB | `.pcb` | yes | needs a key you supply, see below; pad shapes, vias, test pads, silkscreen, outline; both sides drawn side by side as in the file |

Formats are detected from file contents, not the extension, because several
formats share `.brd` and `.cad`. Planned next: Allegro binary, Teboview TVW
and more (see the feature spec).

### ASUS FZ keys

Most FZ files are encrypted. FreeBV does not include the decryption key and
never downloads one. If you have a key, FreeBV asks for it the first time you
open an encrypted file and keeps it in your local settings. A key is 44
hexadecimal words, for example `0x1234abcd`, separated by spaces, commas or
new lines. Unencrypted FZ files open without a key.

### XZZ PCB keys

The part data in XZZ `.pcb` files is DES encrypted. As with FZ, FreeBV does not
include the key and never downloads one: it asks the first time you open an
XZZ file and keeps the key in your local settings. A key is 16 hexadecimal
digits, with or without `0x` in front. FreeBV is not registered as the
default app for `.pcb`, since other programs use that extension too; open
these files from FreeBV or drag them onto the window.

## Workspace

| Crate | Purpose |
|---|---|
| `freebv-core` | Format-independent board model: parts, pins, nets, outline, sides, test points |
| `freebv-formats` | One parser per file format, format detection, BVR3 export |
| `freebv-pdf` | PDF schematics: rendering and text with positions (pdfium), name search with fallbacks, Part Find |
| `freebv-obd` | OpenBoardData client (placeholder) |
| `freebv-store` | Per-board state, annotations, jobs, library (placeholder) |
| `freebv-app` | The viewer (egui/eframe on wgpu), plus `info` and `convert` commands |

All coordinates in the board model are mils (thousandths of an inch).

## Installing

Downloads are on the [Releases](https://github.com/MMorokk/FreeBV/releases) page.

- **Windows:** run `freebv-<version>-windows-x86_64-setup.exe`. It installs for
  your user without admin rights, adds a Start menu entry and an uninstaller,
  and can open boardview files and PDFs with FreeBV (unticked by default).
  The `.zip` is the portable version.
- **Linux:** `install.sh` (in the release, and in `scripts/`) installs the
  AppImage for your user under `~/.local`, with a menu entry, icon and file
  types. No root needed; `--default` also makes FreeBV the default app for
  boardview files, `--uninstall` removes it. You can also just run the AppImage.

  ```sh
  bash install.sh        # private repository: GITHUB_TOKEN=... bash install.sh
  ```

- **NixOS / Nix:** the repository is a flake. See [docs/NIX.md](docs/NIX.md);
  on NixOS `install.sh` prints the same guide.
- **macOS:** open the `.dmg` and drag FreeBV to Applications (not notarized
  yet: right-click and choose Open the first time).

## Building

```sh
cargo build --release
cargo test
```

On NixOS, `nix develop` (or `nix-shell`) gives a shell with the toolchain and
run-time libraries.

Open the viewer, optionally with a board:

```sh
cargo run --release -p freebv-app -- path/to/board.brd
```

Building the viewer and `freebv-pdf` needs Rust 1.95 or newer; the other
library crates build with 1.80. On Linux the window uses Wayland or X11 at run time and needs no extra
packages to build. It runs natively on Wayland whenever `WAYLAND_DISPLAY` is
set (drawing its own title bar where the compositor doesn't, as on GNOME) and
falls back to X11 otherwise. To force X11/XWayland, start it with
`env -u WAYLAND_DISPLAY freebv`.

Try the parsers on a file:

```sh
cargo run -p freebv-app -- info path/to/board.brd
cargo run -p freebv-app -- convert path/to/board.cad out.bvr
```

Sample-board tests read from `tests/fixtures/`, or from the folder in the
`FREEBV_FIXTURES` environment variable. They skip when the files are missing.

Screenshots of the whole UI on the sample boards, drawn on the CPU (no GPU
or display needed):

```sh
FREEBV_SHOT_DIR=/tmp/shots cargo test -p freebv-app --release app::shots::shots -- --ignored
```

### pdfium (for schematics)

The schematic pane renders PDFs with [pdfium](https://pdfium.googlesource.com/pdfium/)
(BSD-3-Clause / Apache-2.0), loaded at run time. Release packages include it.
For a source build, fetch a prebuilt copy:

```sh
scripts/fetch-pdfium.sh target/release   # next to the freebv executable
```

The script pins a pdfium release (`chromium/8193`); set `PDFIUM_RELEASE` to
use another.

FreeBV looks for the library in `FREEBV_PDFIUM` (the file or its folder),
next to the executable, in `../lib` and `../Frameworks` beside it, in the
current folder, and then on the system library path. Without it the board
viewer works as usual and the pane says what is missing. Schematic tests skip
without pdfium, unless `FREEBV_REQUIRE_PDFIUM` is set (CI sets it).

## Viewer controls

| Action | Mouse | Keys |
|---|---|---|
| Pan | drag (left or right button) | arrow keys, Shift for bigger steps |
| Zoom | wheel or pinch | `+` / `-`, Shift for large steps |
| Fit board | | `F` or `Home` |
| Rotate 90 degrees | | `,` / `.` (or `<` / `>`) |
| Flip side | middle click (around the pointer) | `Space` |
| Flip vertical / mirror | | `V` / `M` |
| Butterfly view (both sides) | | `B` |
| Select a net | click a pin | |
| Select parts | click a part, Ctrl+click to add | `Esc` clears |
| Context menu | right click | |
| Find a part, net or pin | | `Ctrl+F` or `/` |
| Multisearch (nets shared by parts) | | `Ctrl+M` |
| Cycle hidden parts (hidden, inactive, active) | | `H` |
| Screenshot to PNG | | `Ctrl+PrintScreen` or `F12` |
| Settings | | `Ctrl+,` |
| Every shortcut | the `?` button | `F1` or `?` |

Search matches as you type. The default Smart mode puts exact names first,
then names that start with or contain the text, then names that match with
separators ignored (`pp3v3s5` finds `PP3V3_S5`), then fuzzy matches (the
letters in order). Type `U4.37` (or `U4-37`) to jump to a pin. Up and Down
pick a result, which is outlined on the board, and Enter jumps to it. The
status bar names whatever is under the pointer straight away; the tooltip
adds detail.

![A PDF on its own, without a board](docs/screenshots/pdf-alone.png)

Files open from the start page's recent files, File > Open, drag and drop,
the command line (`freebv board.brd [schematic.pdf]`) or a double click
once FreeBV is the default app. A PDF on its own (a schematic, a layout)
fills the window; a PDF opened or dropped with a board open, or together
with a board, becomes that board's schematic. Drag and drop doesn't work on
Wayland yet (a winit limitation): File > Default app for file types can
switch FreeBV to X11 (XWayland), or set `FREEBV_WINDOW_SYSTEM=x11`.

**Default app.** File > Default app for file types makes FreeBV open the
ticked board types (.brd .bdv .bvr .fz .cad .gcd .kicad_pcb .asc .hyp .cvg
.alg .epro) and, if ticked, PDFs, for your user only. Installers can do the same
with `freebv --register-file-types [--pdf] [ext...]` and undo it with
`freebv --unregister-file-types`. On Linux this writes a desktop entry,
a MIME package and `~/.config/mimeapps.list` (for an AppImage it points at
the AppImage). On Windows it writes `HKEY_CURRENT_USER\Software\Classes`;
Windows keeps the PDF default for the user to pick, so FreeBV opens the
Default apps page for that. On macOS FreeBV.app declares the types in its
Info.plist and Launch Services is told to use it.

A photo named `<board>-top.jpg` or `<board>-bottom.jpg` (or
`.png`) next to the board file is shown under that side. Settings and recent
files are saved between runs.

## Schematics

![Right click on a pin searches its net in the schematic](docs/screenshots/schematic-board-to-pdf.png)

The schematic pane sits beside the board (right, left or bottom; drag the
edge to resize, 60/40 by default) or pops out into its own window. A PDF
whose name starts with the board's name (`board.pdf`,
`board-schematic.pdf`) opens with the board. Otherwise use
Schematic > Open PDF, or pick from the PDFs next to the board; FreeBV
remembers the choice for each board.

| Action | How |
|---|---|
| Find a part or net in the schematic | right click it on the board (Shift+right click for the menu), the menu's "Find in schematic", or the info panel's Schematic button |
| Select a schematic name on the board | right click or double click it in the PDF; it flashes and the board zooms to it |
| Next / previous hit | `F3` / `Shift+F3`, or Next / Prev |
| Page | `PgDn` / `PgUp` |
| Search the PDF text | the search box in the pane |
| Pan / zoom | drag / wheel (or wheel scrolls, in Options; Ctrl swaps) |

Names are matched as whole words by default. When a name is not found as
is, FreeBV tries variants and says which one matched: without the KiCad sheet
path (`/power/PP3V3`), without `/`, `~` or `!` marks, with a suffix the
schematic adds (`PP3V3_S5` finds `PP3V3_S5_REG`) or without one the board
adds (`PP3V3_S5_REG` finds `PP3V3_S5`). Options also cover match mode, case,
highlight style (filled or outline), inverted colours for a dark schematic,
anti-aliasing and zoom rate.

**Part Find** (Schematic > Part Find) searches a folder of PDFs, to a chosen
depth, for places where several strings sit within a radius of each other,
such as `1uF 16V 0201`. Opening a hit loads that schematic at the spot, and
the board with a matching name next to it.

![Right click on a name in the schematic selects it on the board](docs/screenshots/schematic-pdf-to-board.png)

## Clean-room policy

FreeBV is written from scratch. File formats are implemented from open
documentation, sample files and the layout descriptions in other open source
parsers (OpenBoardView, MIT). No code or assets come from FlexBV or any other
closed-source viewer, and no binaries are decompiled.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
