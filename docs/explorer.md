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

## Navigation, command palette and settings

Click a view in the navigation bar, or use `F2` Explorer, `F3` Map,
`F4` Insights, `F5` Changes, `F6` Duplicates, `F7` Advisor. `v` toggles
the table from Explorer. Compact terminals prioritise the active tab and
`Ctrl+P`. Direct switches leave the previous analysis view and cancel its
running job. Starting Duplicates reads file contents on request.

Press `Ctrl+P` to search 18 commands by name or alias. Use up/down and
`Enter`, or click a match. `Esc` cancels. There is deliberately no removal
command. The palette and navigation are inactive while entering a filter,
viewing key help or reviewing a Trash operation.

Click rows to select, double-click to open or reveal them, and scroll to
move the selection. Right-click goes up in Explorer or back from analysis
views and menus. Click the left or right side of a group heading to change
groups. Advisor categories and the Insights view list are clickable too.
Hover never changes selection. Mouse clicks cannot confirm a Trash move.

Press `,` for Settings. Select an option with the arrows and change it with
left/right, Space or a click. `Enter` applies to this session; `s` applies
and saves. `r` resets the draft to defaults, and `Esc` discards it. The startup
view and sort settings take effect on the next launch after saving. Theme,
hover, double-click interval and navigation visibility apply immediately upon
accepting the settings. Disabling the bar leaves `Ctrl+P` and `,` available.

Only an explicit save writes `$XDG_CONFIG_HOME/disktree-cli/settings.json`
(default `~/.config/disktree-cli/settings.json`). The file contains six
preferences: `mint`, `nav`, `hover`, `double_ms` (0 disables double-click;
250, 450 or 650 ms), `startup` (0 Explorer, 1 Map, 2 Table) and `sort`
(0 size, 1 file count, 2 modified, 3 name). No setting can bypass a removal
confirmation or start an automatic duplicate scan.

## Cleanup Advisor

Press `c` in Explorer or Insights to review the current folder recursively.
A cancellable worker reads the scanner's metadata snapshot, ignoring the
name filter but respecting hidden entries and the selected byte metric.
`r` recomputes suggestions from the snapshot; use `R` in Explorer first to
refresh the underlying scan. No files are read for hashing unless you press
`u` to start the separate duplicate check.

- Left/right or `Tab`: cycle categories. Up/down or `j`/`k`: select an item.
- `Enter`: reveal the item in Explorer, clearing the current filter. `Esc`
  or `c`: return to the previous view. The advisor does not mark, delete,
  execute cleanup commands or approve any removals.
- `u`: check duplicates. `Esc` returns to the advisor. A completed scan's
  logical excess is displayed separately because it may overlap other items.

Rules include package and app cache folders, build output, installed
project dependencies, shared Hugging Face and Ollama stores and Trash.
For example `target` needs a sibling `Cargo.toml`, `node_modules` needs a
sibling `package.json`, and `.venv` needs its own `pyvenv.cfg`. Temporary
files, ComfyUI previews and partial downloads need at least 7 days since
modification, Downloads files 30 days, and other large files 180 days and
at least 1 GiB logical size. Unknown or future dates never qualify by age.

Each matched folder is counted once, without separately ranking descendants.
Each category and the overall ranking show the largest 64 matches; counts
and totals include all matches. These are review candidates, **not projected
savings**. Age does not prove disuse. Shared stores and project environments
can contain active data: use the appropriate manager to inspect them.

## Verified duplicates (Unix)

Press `u` from Explorer or Insights to scan the entire current folder, not
just the text filter. Hidden entries follow `H`. The worker uses the current
scanner snapshot; refresh with `R` first if the directory has changed. It
runs only on request. `Esc` cancels or closes the view. `r` repeats hashing
against the available snapshot. Large model collections can require many
GiB of disk reads. Progress counts the planned comparison work (including
work skipped by sampling or cache hits). Throughput counts bytes read from
candidate files, not physical storage traffic. ETA is an estimate, especially
when later candidates have different cache hit rates.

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

### Duplicate hash cache

The duplicate scanner stores full SHA-256 digests and hashed metadata keys,
not file names, paths, samples or contents. The Unix cache lives at
`$XDG_CACHE_HOME/disktree-cli/duplicate-hashes` (normally
`~/.cache/disktree-cli/duplicate-hashes`). It is separate from the directory
scan cache: `--fresh` refreshes the filesystem scan, not these hashes. To
start completely cold, remove this one cache file with DiskTree closed.
Keep it private: a digest can reveal a match with known content.

Keys incorporate the format version, device, inode, length, link count,
mtime and ctime with nanosecond precision. Only regular single-link files
qualify. Digest records have an 8 MiB payload cap (131,072 entries), a
checksum and atomic private-file replacement. Corrupt or incompatible data
is treated as a miss. Metadata reuse is an optimization, not a proof of
content: a mixed cached/new size group can still read comparison samples.
A scan only considers files present in its active directory snapshot.

Run the isolated, synthetic benchmark with:

```sh
cargo test --locked --release -p disktree-cli --bin disktree-cli \
  benchmark_duplicate_cache -- --ignored --nocapture
```

This times grouping and hashing only, excluding fixture creation, directory
scanning, cache loading/saving, UI and pre-Trash verification.

## Move one item to Trash (Unix)

In Explorer, table or duplicate results, `Delete` or uppercase `X` opens a
review of **one selected item**, never the marked list. Review the full path.
For a folder this is one move of the folder **with all contents**, including
hidden and filtered entries. Type uppercase `TRASH` and press `Enter` to
confirm. `Esc`, `n` or a blank `Enter` cancels. There is no bulk approval,
permanent-delete fallback or option to skip the prompt. If the full path
cannot be displayed, enlarge the terminal or cancel.

For a duplicate, DiskTree first opens both files and compares every byte
without using the hash cache. `Esc` cancels this check. Only a successful
comparison can open a fresh confirmation for that exact pair. Nothing is
approved automatically. The normal Explorer action is a single-item move,
not a claim that a duplicate exists.

DiskTree rechecks target and survivor identities, metadata and parent
directories on the worker just before backend handoff. This narrows but
cannot eliminate races with other processes: desktop Trash tools operate
on paths, and other writers can still change files or folder contents. Do
not move items while another process is rewriting them. After handoff a
move cannot be cancelled. The terminal UI requires `gio trash` or `trash-put`
on Linux, or macOS Trash; it refuses the legacy XDG rename fallback.
A successful move requests cache invalidation and a root refresh, retiring
stale duplicate results. Press `r` to scan again. Use the desktop Trash to
restore items. Trash may not free space until emptied separately.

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
