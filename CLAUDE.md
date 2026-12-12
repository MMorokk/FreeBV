# FreeBV: notes for contributors and coding agents

FreeBV is a from-scratch, open source boardview viewer in Rust (egui on
wgpu), GPL-3.0-or-later. Linux and Windows first, macOS too.

## Ground rules

- **Clean room.** Build from public docs, open samples and observed
  behaviour. Never decompile other viewers, never copy code or assets
  from proprietary or source-available projects (WrenchBoard, FlexBV,
  ...). MIT/BSD/Apache code (e.g. OpenBoardView) may be studied and
  credited, not pasted under a different licence.
- **No vendor files.** Test boards must be openly licensed; list each in
  `tests/fixtures/SOURCES.md` with its licence and hash in `SHA256SUMS`.
  Big boards are fetched by `tests/fixtures/fetch-external.sh`, not
  committed.
- **No secrets.** FreeBV ships no ASUS FZ or XZZ key; tests use made-up
  keys. Never put a key or token in the repo, tests or CI.
- **Dependencies** must pass `cargo deny check licenses` (`deny.toml`).
- **No guessing.** Unknown or broken files fail with a clear error;
  generated data (e.g. outlines) is flagged as generated; lookups only
  offer real names.

## Layout

| Crate | What |
|---|---|
| `freebv-core` | board model (mils, `PartId`/`PinId`/`NetId`, `BoardBuilder`) |
| `freebv-formats` | parsers, format detection (`Registry` of `FormatHandler`s), BVR3 export |
| `freebv-pdf` | schematic PDFs via pdfium, loaded at run time |
| `freebv-proto` | notes/readings records shared with FreeBV_SRV (keep its API stable) |
| `freebv-store` | local store: notes, readings, library, jobs, guides |
| `freebv-os` | file associations and OS glue |
| `freebv-plugin-host` | runs plugins (WASM components on Wasmtime) with permission-checked host calls |
| `freebv-app` | the viewer; `src/app/` holds the main window split by area |

Inside `freebv-app/src/app/`: `mod.rs` (state, opening files), `actions.rs`
(every state change goes through `Action` and `apply`), `frame.rs`,
`menus.rs`, `canvas.rs`, `info_panel.rs`, `search_ui.rs`, `settings_ui.rs`,
`windows.rs`, `widgets.rs`, `tests.rs`, `shots.rs`. Keep new files small
(a few hundred lines); add a module rather than growing a big one.

## Build and test

```sh
scripts/fetch-pdfium.sh /tmp/pdfium            # once
cargo build --workspace --all-targets --locked
FREEBV_PDFIUM=/tmp/pdfium FREEBV_REQUIRE_PDFIUM=1 cargo test --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
```

CI (`.github/workflows/ci.yml`) runs the same on Linux, Windows and macOS,
plus MSRV checks: library crates **1.80**, `freebv-app`, `freebv-pdf` and
`freebv-plugin-host` **1.95**. Pin dependencies that would raise the library MSRV.

- Performance budgets: `sh tests/fixtures/fetch-external.sh`, then
  `cargo test -p freebv-app --release perf_budgets -- --ignored --nocapture`.
  See `docs/PERFORMANCE.md`; never loosen a budget silently.
- Screenshots without a GPU:
  `FREEBV_SHOT_DIR=dir cargo test -p freebv-app --release app::shots::shots -- --ignored`.
- App tests must stay fast (the whole suite well under a few seconds);
  mark slow ones `#[ignore]` and run them in CI on purpose.

## UI rules

- **Colours come from the theme.** Board colours live in
  `render::Palette` (custom palettes are user-editable); widget and
  overlay colours live in `theme::Theme` (dark and light). Don't write
  `Color32::from_rgb(...)` in UI code; add a field instead.
- Board text goes through `render::text_step` / `glyphs::TextBatch`, never
  at exact zoom-dependent sizes (it thrashes egui's font atlas).
- Every non-ASCII symbol in UI strings must have a glyph in the bundled
  fonts (`ui_symbols_have_glyphs` checks; add new UI files to its list).
- Ground pins gray and not clickable, NC pins blue and not clickable
  (FlexBV habit).
- Keyboard shortcuts are commands in `keys.rs` and remappable.

## Extension points (plugins later)

Community plugins (WASM, permissioned) are planned before 1.0. When adding
features, prefer open registries keyed by string ids over closed enums and
if-chains (formats, commands, panels, overlays), keep the board model
serialisable (`freebv-core` types derive serde), and leave `plugin:<id>/<key>` room in notes.

`freebv-app/src/ext/` holds the app-side seams: `CommandRegistry`
(commands by string id; `Action::RunCommand`), `Panels` (the `Panel`
trait, shown as windows, listed in View), `Overlays` (board-space
`DrawList`s painted after the board) and `EventBus` (`AppEvent`s handed
to panels and overlays once per frame), and `context` (board and
selection as plain data by name, for plugins and the planned AI help,
which should be a `Panel`). Notes carry plugin data in `Note::ext`
(`plugin:<id>/<key>`); settings keep `plugins` (installed, granted
permissions, developer mode). New windows and board markings
should use these rather than new fields and branches in `app/`.

Plugins themselves: `wit/` is the interface (MIT OR Apache-2.0, see
`LICENSE-PLUGIN-EXCEPTION`), `freebv-plugin-host` runs them, `plugins/` holds
example and hostile test plugins (own workspace, built by
`scripts/build-plugins.sh`). Every new host call checks a `Permission`;
never add one that reaches secrets, paths or other plugins. See
`docs/PLUGINS.md`.

A new format is a `FormatHandler` registered in
`freebv_formats::Registry::with_builtins` (string id, sniff order), not a
new branch in a detection chain. UI lists of formats and extensions come
from the registry.

## Pull requests

One topic per PR, with a short description of what and why, and
screenshots for visible changes. Behaviour-neutral refactors say so.
