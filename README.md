# DiskTree TUI

**Find what fills your disk, see what changed, and review what to keep — from a terminal.**

`dtree` pairs a directory list with a keyboard- and mouse-driven treemap. It works in a local terminal, over SSH and inside tmux. No desktop session or graphics protocol is required to explore a disk.

![DiskTree TUI showing a directory list and nested treemap](assets/tui/explorer.png)

[Install](#install) · [Controls](#controls) · [Safety](#before-moving-anything-to-trash) · [User guide](docs/explorer.md) · [Upstream desktop app](https://github.com/Jabbslad/disktree/blob/tui/README.upstream.md)

This is an independently maintained terminal-focused fork of [Tobi Lütke's DiskTree](https://github.com/tobi/disktree). The original project provides the scanner, disk accounting, treemap algorithm, removal safeguards and original terminal interface. This fork develops the interactive **Soft Mosaic** view, analysis tools and preferences on `tui`. It is not an official upstream release.

## Install

### Linux binaries

The first beta targets **x86-64** and **ARM64** Linux. When published, the static archives and `SHA256SUMS` will appear under [Releases](https://github.com/Jabbslad/disktree/releases). Until then, build from source below.

Download the archive for your architecture and `SHA256SUMS` into the same empty directory.

To verify the archive's GitHub build provenance **before extracting or installing**, run the following in the download directory with a current GitHub CLI. Replace `COMMIT` with the full source commit from the release notes:

```bash
gh attestation verify "dtree-0.1.0-linux-$(uname -m).tar.gz" \
  --repo Jabbslad/disktree --signer-workflow Jabbslad/disktree/.github/workflows/tui.yml \
  --source-digest COMMIT --deny-self-hosted-runners
```

The same command works on the extracted `dtree` executable and `SHA256SUMS`. Add `--bundle provenance.jsonl` to use the signed bundle attached to the release instead of looking it up on GitHub.

Check the archive checksum and install:

```bash
version=0.1.0
name="dtree-$version-linux-$(uname -m)"
awk -v file="$name.tar.gz" '$2 == file { print }' SHA256SUMS | sha256sum --check - &&
  tar -xzf "$name.tar.gz" &&
  install -Dm755 "$name/dtree" "$HOME/.local/bin/dtree"
```

Ensure `~/.local/bin` is on your `PATH`. `dtree --version` should print `dtree 0.1.0`. For Trash operations, install `gio` (GLib) or `trash-put` (trash-cli). Browsing and analysis work without either.

### From source

Use Rust 1.97 or later. This builds just the terminal application, not the GPUI desktop app:

```bash
cargo install --locked --git https://github.com/Jabbslad/disktree --branch tui dtree
```

Or, from a checkout of `tui`, run `cargo install --locked --path crates/dtree`. Cargo installs to `~/.cargo/bin` by default. The `dtree` package has its own version; it does not replace the original `disktree` desktop command or `disktree-cli` SSH helper.

## First run

```bash
dtree                 # current directory
dtree ~               # home directory
dtree --fresh ~/Downloads
dtree -a ~/models     # apparent rather than allocated sizes
dtree --json .        # structured output for scripts
```

Start with a folder you know. Larger rectangles mean more storage. Press `Tab` to focus the map, use the arrows to select a tile, then `Enter` to open it. `h` goes up one level. Press `Ctrl+P` to search commands or `?` for help.

![Searchable command palette](assets/tui/commands.png)

## Controls

| Key | Action |
| --- | --- |
| `F2` / `F3` / `v` | Explorer / full map / table |
| `j` `k` / `Enter` / `h` | Select / open / parent |
| `Alt+Left` / `Alt+Right` | Back / forward in navigation history |
| `/` / `s` / `H` / `a` | Filter / sort / hidden entries / apparent size in Explorer |
| `i` or `F4` | Insights: types, largest files, modification age and caches |
| `d` or `F5` | Space Changes: save a baseline with `s` and compare later |
| `u` or `F6` | Find duplicates in this folder; `Esc` cancels |
| `c` or `F7` | Read-only Cleanup Advisor with reasons and review guidance |
| `,` / `t` | Settings / switch between the Omarchy palette and Mint |
| `R` | Refresh the scan root from Explorer |
| `Delete` or `X` | Review a single item for Trash, never the marked list |
| `Esc` / `q` | Return from a view / quit from Explorer |

Click a tab or breadcrumb to navigate. Click a row to select, double-click to open or reveal, and right-click to go back. Split view needs at least 78 columns and 18 rows; smaller terminals use the compact list.

## Understand storage

| Storage Insights | Cleanup Advisor |
| --- | --- |
| ![Storage classified by type and size](assets/tui/insights.png) | ![Ranked candidates and review guidance](assets/tui/advisor.png) |

Screenshots are real terminal captures using synthetic files and apparent sizes. A category is an estimate based on names and paths, not a guarantee of reclaimable space. An old modification date does not mean a file is unused. Prefer a package or model manager for shared stores.

**History is opt-in.** Press `d`, refresh with `R`, then `s` to save a snapshot. Later, compare using the same scan root, folder and accounting settings. No scheduled task or background service is installed.

**Duplicates are opt-in.** Large comparisons can read many GiB. The scanner groups by length, samples large files and compares full SHA-256 digests, reusing cached hashes for unchanged files. Duplicate excess is logical content, not a prediction of free space. Sparse files and shared extents can make those numbers very different.

## Before moving anything to Trash

- `Delete` or `X` reviews **one** selected file or folder. A folder move includes **all contents**, even hidden or filtered entries.
- Read the full path. Only typing uppercase `TRASH` and pressing `Enter` confirms. `Esc` cancels. There is no bulk approval, permanent deletion fallback or setting to bypass confirmation.
- In duplicate results, the app independently compares both files byte for byte before opening a fresh confirmation. It rechecks their identities before handing off to Trash. A normal Explorer move does not require another copy to exist.
- Desktop Trash tools operate on paths. Avoid moving items while another process changes them. Restore through your desktop Trash; it may keep using disk space until emptied separately.

## Settings and local data

Preferences are saved only with `s` in Settings. The default paths below honour the corresponding XDG environment variables:

| Data | Default location |
| --- | --- |
| Preferences | `~/.config/disktree-cli/settings.json` |
| Saved comparisons | `~/.local/state/disktree-cli/history-v1/` |
| Duplicate hashes | `~/.cache/disktree-cli/duplicate-hashes` |

The scanner has a separate cache. See `dtree --help` for storage modes and the [terminal guide](docs/explorer.md) for retention, keybindings and benchmarks.

## Development and attribution

- Terminal branch: [`tui`](https://github.com/Jabbslad/disktree/tree/tui). `main` tracks upstream. Terminal tags use `tui-v*` rather than the desktop release namespace.
- [Build and review a draft](docs/tui-release.md). Next priorities are wider terminal compatibility testing and improving review guidance for shared storage.
- [Original DiskTree documentation](https://github.com/Jabbslad/disktree/blob/tui/README.upstream.md) · [MIT license](LICENSE) · Copyright © 2026 Tobi Lütke.
