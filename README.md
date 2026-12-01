# FreeBV

FreeBV is a free and open source PCB boardview viewer for board-level repair,
written in Rust. It aims to match the feature set of commercial boardview
viewers, with every feature free. It runs on Linux and Windows first, with
macOS also supported.

> **Status: early development.** The board model and the first file parsers
> are in place. The graphical viewer (egui on wgpu) is not built yet.

## Supported formats

| Format | Extension | Read | Notes |
|---|---|---|---|
| Testlink BRD, plain and encoded | `.brd` | yes | |
| Testlink BRD2 (`BRDOUT:`) | `.brd` | yes | |
| Honhan BDV | `.bdv` | yes | needs real samples to confirm |
| Boardview Raw 1 and 3 | `.bvr` | yes | BVR3 can also be written |
| GenCAD 1.4 | `.cad` | yes | outline, parts, pins, nets, values |
| ASUS FZ | `.fz` | yes | encrypted files need a key you supply, see below |

Formats are detected from file contents, not the extension, because several
formats share `.brd` and `.cad`. Planned next: Teboview TVW, PADS
ASCII, KiCad, Eagle, XZZ and more (see the feature spec).

### ASUS FZ keys

Most FZ files are encrypted. FreeBV does not include the decryption key and
never downloads one. If you have a key, FreeBV asks for it the first time you
open an encrypted file and keeps it in your local settings. A key is 44
hexadecimal words, for example `0x1234abcd`, separated by spaces, commas or
new lines. Unencrypted FZ files open without a key.

## Workspace

| Crate | Purpose |
|---|---|
| `freebv-core` | Format-independent board model: parts, pins, nets, outline, sides, test points |
| `freebv-formats` | One parser per file format, format detection, BVR3 export |
| `freebv-pdf` | PDF schematic pane (placeholder) |
| `freebv-obd` | OpenBoardData client (placeholder) |
| `freebv-store` | Per-board state, annotations, jobs, library (placeholder) |
| `freebv-app` | The application. For now a command-line tool |

All coordinates in the board model are mils (thousandths of an inch).

## Building

```sh
cargo build --release
cargo test
```

Try the parsers on a file:

```sh
cargo run -p freebv-app -- info path/to/board.brd
cargo run -p freebv-app -- convert path/to/board.cad out.bvr
```

Sample-board tests read from `tests/fixtures/`, or from the folder in the
`FREEBV_FIXTURES` environment variable. They skip when the files are missing.

## Clean-room policy

FreeBV is written from scratch. File formats are implemented from open
documentation, sample files and the layout descriptions in other open source
parsers (OpenBoardView, MIT). No code or assets come from FlexBV or any other
closed-source viewer, and no binaries are decompiled.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
