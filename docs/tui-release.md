# Preparing a DiskTree TUI Linux beta

The `tui` branch maintains the terminal product. `crates/dtree/Cargo.toml` is
the source of its version. The original CLI and desktop packages keep their
upstream versions, binary names and SSH helper entry points. Do not use the
upstream `v*` tags or desktop release workflow for a terminal build.

## Build and smoke-test locally

Use a Linux checkout with Rust 1.97.0, Python 3.11+, GNU tar, gzip, sha256sum
and QEMU user-mode emulation for the non-native architecture. From the root:

```bash
export RUSTUP_TOOLCHAIN=1.97.0
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
cargo xtask lint
cargo test --locked -p dtree -p disktree-cli -p disktree-core -p disktree-scanner
scripts/package-tui.sh
scripts/check-tui-packages.sh
```

The scripts write two static Linux archives and a checksum manifest under
`target/tui-release/<version>/`. The smoke test extracts both archives in
an isolated directory, checks the packaged executable's version and scans a
known file using memory-only storage. QEMU coverage is not native ARM testing.
Test navigation separately in an interactive terminal. Do not use personal
files for Trash tests.

## GitHub Actions

`DiskTree TUI` runs the terminal gates on pushes to `tui` and pull requests
against it. For a new beta version, update the package manifest, lockfile and
README example together. Run the workflow manually on `tui` with `draft`
selected to stage verified archives and generated notes without publishing.
Alternatively an explicitly pushed `tui-v<version>` tag triggers the draft
job; note that pushing a tag itself makes the tag public. Normal pushes do
not create releases. The workflow never publishes a draft.

The hosted build job has read-only repository access. A separate job issues
GitHub build provenance for both archives, both enclosed executables and
`SHA256SUMS`, then verifies all five subjects against the workflow and source
commit. Only the draft job can write releases. Builds on pull requests and
ordinary branch pushes cannot issue these attestations.

For an existing draft, dispatch `stage_only=true` on `tui`. This overrides
`draft` and leaves all releases untouched. Download the run's `tui-linux`
and `tui-provenance` artifacts within one day. Check the manifest and verify
the five subjects with `gh attestation verify`, `--repo Jabbslad/disktree`,
`--signer-workflow Jabbslad/disktree/.github/workflows/tui.yml`,
`--deny-self-hosted-runners` and `--source-digest` set to the run's full
commit SHA. Include the run URL and SHA in the release notes. Only attach
these CI-produced packages, manifest and `provenance.jsonl` after verification.
Check the target SHA and draft state again after uploading. Publishing is a
separate manual decision.
