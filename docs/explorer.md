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

## Verified duplicates (Unix)

Press `u` from Explorer or Insights to scan the entire current folder, not
just the text filter. Hidden entries follow `H`. The worker uses the current
scanner snapshot; refresh with `R` first if the directory has changed. It
runs only on request. `Esc` cancels or closes the view. `r` repeats hashing
against the available snapshot. Large model collections can require many
GiB of disk reads. No hashes or file contents are saved.

The scan groups nonempty regular files by logical length. For candidates
larger than 128 KiB it hashes the first and last 64 KiB before doing a full
SHA-256 pass on sample matches. Smaller candidates are hashed in full once.
Only full hashes create groups. Symlinks, multiply linked files, duplicate
inode identities, common Trash directories and unsafe or changed candidates
are excluded. The extra content estimate is logical size times the number
of extra copies. Sparse files, compression, reflinks and the Trash itself
mean that actual free space can differ substantially.

Use left/right to switch groups, up/down to select a copy and `Enter` to
reveal it. The list makes no assumption about which copy is the original.

## Move one item to Trash (Unix)

In Explorer, table or duplicate results, `Delete` or uppercase `X` opens a
review of **one selected item**, never the marked list. Review the full path.
For a folder this is one move of the folder **with all contents**, including
hidden and filtered entries. Type uppercase `TRASH` and press `Enter` to
confirm. `Esc`, `n` or a blank `Enter` cancels. There is no bulk approval,
permanent-delete fallback or option to skip the prompt. If the full path
cannot be displayed, enlarge the terminal or cancel.

DiskTree rechecks the target's identity, metadata and removal guards before
submitting the move. A duplicate review also shows a separate verified copy
and checks that its identity and metadata have not changed. The hash is not
recomputed during confirmation. A successful move invalidates cached scan
data and requests a root refresh. Use the desktop Trash to restore items.
Moving to Trash may not free space until it is emptied separately.

## Storage insights

Press `i` for the whole current folder, including descendants. The report
uses the current scan, hidden-file policy and allocated/apparent setting;
the Explorer name filter does not narrow it. No files are opened, hashed,
marked or deleted. Analysis yields between directories. New snapshots and
subtree refreshes invalidate the report.

Use `1`–`4`, `Tab` or the left/right arrows to switch lists:

1. Largest files
2. Files modified within seven days
3. Files last modified at least 180 days ago
4. Cache-like folders (including dependency directories)

Each list shows the 32 largest nonzero entries. Its total includes all matches.
Use `j`/`k` or up/down to select, then `Enter` after analysis to reveal the
entry in Explorer, clearing any name filter. `Esc` or `i` closes the report.

The type breakdown estimates one category per entry by name and location.
For example, a `.gguf` or `.safetensors` file in a cache counts as an AI
model, not twice. The separate lists overlap: the same file may also be
recent and inside a cache folder. Nested cache folders are counted only at
the outermost matching folder below the current path. None of these totals
is a promise of recoverable space. Modification time is neither last access
nor evidence of new disk usage; unknown or future dates are excluded from
both time windows.

## Space changes

Press `d` from Explorer or Insights. History is opt-in: the first time, press
`R` to refresh the scan root, wait for the results, then `s` to save a local
baseline. Later, run `dtree --fresh` with the same root, navigate to the
same folder and press `d` again. The current view is compared with the most
recent matching snapshot. `R` also updates an open comparison. Saving records
the displayed scan, which may be cached; it does not force a new scan.

- Left/right: older/newer saved baseline. `1`: latest. `2` / `3`: newest
  baseline saved at least 24 hours / seven days ago. These use save times,
  not file modification dates. Missing history is never extrapolated.
- Up/down or `j`/`k`: select a change. `Enter`: open an existing folder.
  `Esc` or `d`: return. Only `s` writes a history snapshot.
- Rows are immediate child directories, including their recursive sizes,
  sorted by absolute change. `[files here]` combines direct non-directory
  entries. Renames appear as one disappearance and one addition. The name
  filter is ignored. Totals reflect scan accounting, not volume free space.

Snapshots are scoped by scan root, current folder, byte metric, hidden policy,
depth, mount boundaries, link following and hardlink deduplication. Use the same
settings to compare. Incomplete scans or reported read errors block saving.
Local JSON records contain paths, immediate folder names, sizes, settings and
timestamps, not individual file names or contents. Files under
`$XDG_STATE_HOME/disktree-cli/history-v1/` (default
`~/.local/state/disktree-cli/history-v1/`) retain up to 32 snapshots or 16 MiB
per scope. Remove the corresponding JSON file to forget its history. No daemon
or scheduled task is installed.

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
