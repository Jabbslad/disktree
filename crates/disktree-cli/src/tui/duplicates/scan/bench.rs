//! Cold and warm refer to the persisted hashes, not the OS page cache.
#![cfg(unix)]

use super::{Progress, Results, cache::Cache, scan_with_cache};
use disktree_scanner::{NodeFlags, NodeKind, TreeArena};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Instant,
};

const MIB: usize = 1024 * 1024;

fn fixture(root: &Path) -> io::Result<TreeArena> {
    fs::create_dir(root)?;
    let mut tree = TreeArena::new(root.to_owned(), "benchmark");
    let mut add = |name: &str, data: &[u8]| -> io::Result<()> {
        fs::write(root.join(name), data)?;
        let len = data.len() as u64;
        tree.add_child(
            tree.root(),
            name,
            NodeKind::File,
            len,
            len,
            1,
            NodeFlags::new(NodeKind::File),
        );
        Ok(())
    };

    // 51 MiB total. Only a full hash distinguishes the third large file.
    let mut data = vec![42; 12 * MIB];
    add("large-a", &data)?;
    add("large-b", &data)?;
    data[6 * MIB] ^= 1;
    add("different-middle", &data)?;
    for name in ["small-a", "small-b", "small-c"] {
        add(name, &data[..4 * MIB])?;
    }
    add("unique-a", &data[..MIB])?;
    add("unique-b", &data[..2 * MIB])?;
    tree.finish_building();
    Ok(tree)
}

fn normalized(results: &Results) -> Vec<Vec<PathBuf>> {
    let mut groups = Vec::new();
    for group in &results.groups {
        let mut paths: Vec<_> = group.iter().map(|f| f.path.clone()).collect();
        paths.sort_unstable();
        groups.push(paths);
    }
    groups.sort_unstable();
    groups
}

#[test]
#[ignore = "manual duplicate hash cache benchmark"]
fn benchmark_duplicate_cache() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let base = temp.path().canonicalize()?;
    let root = base.join("fixture");
    let tree = fixture(&root)?;
    let cache_path = base.join("hashes");
    let run = |label: &str, cache: &mut Cache| -> io::Result<_> {
        let progress = Progress::default();
        let start = Instant::now();
        let results =
            scan_with_cache(&tree, tree.root(), false, &progress, cache)?;
        let elapsed = start.elapsed();
        let bytes = progress.bytes.load(Ordering::Relaxed);
        let hits = progress.hits.load(Ordering::Relaxed);
        let groups = results.groups.len();
        let copies: usize = results.groups.iter().map(Vec::len).sum();
        let excess = results.excess();
        eprintln!(
            "{label}: scan={elapsed:?} bytes_read={bytes} hits={hits} \
             groups={groups} copies={copies} excess_bytes={excess}"
        );
        Ok((normalized(&results), excess, bytes, hits))
    };

    let mut cache = Cache::load_from(&cache_path);
    let (cold, cold_excess, cold_bytes, cold_hits) = run("cold", &mut cache)?;
    cache.save()?;
    let (warm, warm_excess, warm_bytes, warm_hits) =
        run("warm", &mut Cache::load_from(&cache_path))?;

    assert_eq!(cold_hits, 0);
    assert_eq!(
        cold,
        vec![
            vec![root.join("large-a"), root.join("large-b")],
            vec![
                root.join("small-a"),
                root.join("small-b"),
                root.join("small-c")
            ],
        ]
    );
    assert_eq!(cold_excess, 20 * MIB as u64);
    assert_eq!(warm, cold);
    assert_eq!(warm_excess, cold_excess);
    assert!(warm_bytes < cold_bytes);
    assert!(warm_hits > 0);
    Ok(())
}
