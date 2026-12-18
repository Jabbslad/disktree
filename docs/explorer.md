# Soft Mosaic terminal explorer

Build and run the terminal application without the desktop front end:

```sh
cargo build --locked --release -p disktree-cli
./target/release/disktree-cli ~
```

Explorer opens in split view on terminals at least 78 columns by 18 rows.
Smaller terminals use a compact list. `f` toggles the full-width mosaic.
`Tab` switches focus, arrows move spatially on the map, and `j` / `k` move
through list order. `Enter` descends and `h` ascends. Click a component in
the top path to return to an ancestor. `Alt+Left` and `Alt+Right` navigate
history, restoring the selected name, filter, sort, focus and fullscreen
state. History holds up to 128 locations per direction in memory.

Use `/` to filter, `s` to change sort order, `a` to toggle apparent size,
`H` to toggle hidden entries, `t` to switch between Omarchy and Mint,
`v` for the table, and `?` for more controls. Space marks paths; it does
not delete anything.

## Reproducing the warm redraw benchmark

```sh
cargo test --locked --release -p disktree-cli --bin disktree-cli \
  benchmark_explorer -- --ignored --nocapture
```

The manual test builds a synthetic flat directory of files, warms the view,
then averages 20 alternating `j` / `k` key events plus draws and 20 alternating
hover-state redraws in Ratatui's 120×36 in-memory backend. It measures neither
startup, scanning, cache misses, mouse event dispatch, terminal output nor SSH.
The top rows stay selected; rotating a tail entry into the mosaic may require
new geometry. Large fixtures have more entries grouped into Other and fewer
individually drawable tiles, so more entries need not mean longer warm draws.

One local comparison, microseconds per iteration (not CI thresholds):

| Files | Keys before | Keys after | Hover before | Hover after |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 502.62 | 112.23 | 443.04 | 111.63 |
| 1,000 | 10,358.82 | 92.82 | 8,820.39 | 92.25 |
| 10,000 | 120,781.77 | 87.77 | 104,209.20 | 87.95 |
| 100,000 | 1,284,033.50 | 88.00 | 1,119,858.59 | 87.53 |

Baseline: `12518c6` with the same `tui/benchmark.rs` test module and fixed
Mint test palette. Both builds used Rust 1.97.0 and the release profile.

The view cache retains one directory of sorted IDs and sizes. Changing the
path, filter, sort, metric, hidden setting or scanner snapshot invalidates it.
The mosaic reuses geometry and nested labels across style changes and tracks
the view generation, viewport and represented entries. Detail summaries are
bounded to 32 entries. Scanner events are applied in order, with a single
visible-view rebuild per batch of up to 128 events.
