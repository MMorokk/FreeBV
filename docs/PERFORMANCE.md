# Performance

FreeBV should stay smooth on big boards. This page lists the tools for
measuring it and the budgets CI holds it to.

## Budgets in CI

The `Performance budgets` CI job runs

```sh
sh tests/fixtures/fetch-external.sh   # the big boards, once
cargo test -p freebv-app --release perf_budgets -- --ignored --nocapture
```

For a few real boards (including BeagleBone-AI and CutiePi, fetched by the
script) and a synthetic 100,000-pin board it checks:

| What | Budget |
|---|---|
| Load (parse + scene) | 150 ms to 1.5 s, by board |
| Triangles in the fitted view | about 25% over the measured count, by board |
| Building the board view, fitted | 15 to 40 ms, by board |
| Wheel zoom in and out, frame time | median 10 ms, p95 30 ms, worst 60 ms |
| Glyph pixels uploaded while zooming | 200,000 in total |
| Whole font atlas re-uploads while zooming | none |
| Font atlas fill after zooming | 50% |

Counts (triangles, uploads) don't depend on the machine, so their budgets
are tight. Times are several times what a CI runner needs, so only a real
regression trips them. The job writes its table to the run summary.

If a change needs more, raise the budget in `perf_budgets` in
`crates/freebv-app/src/app/shots.rs` and say why in the pull request.

## Measuring by hand

All of these are ignored tests; run them in release with `--nocapture`.

| Test | Shows |
|---|---|
| `interaction_frame_times` | UI and tessellation time per frame for hover, zoom, net selection, butterfly and search |
| `zoom_trace` | Median, p95 and worst frame of a long zoom, texture uploads and atlas size (`FREEBV_TRACE_BOARDS`, `FREEBV_TRACE_PPP`, `FREEBV_TRACE_PDF`) |
| `load_times` | Parse and scene time of every fixture |
| `shape_census` | What the board view is made of: shapes and triangles by kind |

In the real app, `FREEBV_PERF_LOG=1` prints startup marks and, once a second
while drawing, the frame count, UI time and the longest gap between frames.
`FREEBV_PERF_CAUSES=1` with it prints why each frame was drawn.

## What keeps zoom fast

- Board text is laid out at fixed size steps and scaled
  (`render::text_step`).
- Board text uses its own font family without sub-pixel binning: scaled text
  gains nothing from four copies of every glyph, and they filled the font
  atlas four times as fast.
- Characters are laid out once per size step and cached (`glyphs.rs`); a
  label is its characters' quads. egui only keeps a layout for one frame,
  so every zoom step used to shape every visible label again.
- After a board loads, its characters are rasterised at every size step,
  one step per frame, so a zoom never meets an empty size.
- Outlines, silkscreen and pads drop points closer than a pixel apart, and
  parts a few pixels across are drawn as a box.
