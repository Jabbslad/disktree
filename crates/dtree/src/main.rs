//! Independently versioned `DiskTree TUI` entry point.
fn main() -> anyhow::Result<()> {
    disktree_cli::run("dtree", env!("CARGO_PKG_VERSION"))
}
