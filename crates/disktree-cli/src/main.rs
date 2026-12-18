//! Original CLI name and version for desktop and SSH helper compatibility.
fn main() -> anyhow::Result<()> {
    disktree_cli::run("disktree-cli", env!("CARGO_PKG_VERSION"))
}
