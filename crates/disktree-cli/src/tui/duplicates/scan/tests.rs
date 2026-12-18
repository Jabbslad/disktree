use super::*;
use disktree_scanner::NodeFlags;
fn add(tree: &mut TreeArena, name: &str, len: u64) {
    let mut flags = NodeFlags::new(NodeKind::File);
    flags.set(NodeFlags::HIDDEN, name.starts_with('.'));
    tree.add_child(tree.root(), name, NodeKind::File, len, len, 1, flags);
}
#[test]
fn full_hash_rejects_identical_samples_with_different_middle() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut tree = TreeArena::new(root.clone(), "test");
    let mut data = vec![42u8; BLOCK + 1];
    for (name, mid) in [("one", 5), ("two", 5), ("three", 6), (".hidden", 5)] {
        data[BLOCK / 2] = mid;
        fs::write(root.join(name), &data).unwrap();
        add(&mut tree, name, data.len() as u64);
    }
    fs::write(root.join("unique"), b"abcd").unwrap();
    add(&mut tree, "unique", 4);
    tree.finish_building();
    let p = Progress::default();
    let report = scan(&tree, tree.root(), false, &p).unwrap();
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].len(), 2);
    assert_eq!(report.excess(), data.len() as u64);
    assert_eq!(
        p.bytes.load(Ordering::Relaxed),
        3 * (2 * SAMPLE + data.len()) as u64
    );
    let hidden = scan(&tree, tree.root(), true, &Progress::default()).unwrap();
    assert_eq!(hidden.groups[0].len(), 3);
}
#[test]
fn mixed_warm_and_new_files_share_the_same_comparison_group() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut tree = TreeArena::new(root.clone(), "test");
    let data = vec![9u8; BLOCK];
    let mut db = cache::Cache::load_from(&root.join("hashes"));
    for name in ["one", "two", "new"] {
        fs::write(root.join(name), &data).unwrap();
        add(&mut tree, name, BLOCK as u64);
    }
    tree.finish_building();
    let hash: [u8; 32] = Sha256::digest(&data).into();
    db.put(&Stamp::at(&root.join("one")).unwrap(), hash);
    let p = Progress::default();
    let groups =
        scan_with_cache(&tree, tree.root(), true, &p, &mut db).unwrap();
    assert_eq!(groups.groups[0].len(), 3);
    assert_eq!(p.hits.load(Ordering::Relaxed), 1);
    assert_eq!(
        p.done.load(Ordering::Relaxed),
        p.total.load(Ordering::Relaxed)
    );
    let mut altered = data;
    altered[BLOCK / 2] = 0;
    fs::write(root.join("replacement"), altered).unwrap();
    fs::rename(root.join("replacement"), root.join("two")).unwrap();
    let p = Progress::default();
    let changed =
        scan_with_cache(&tree, tree.root(), true, &p, &mut db).unwrap();
    assert_eq!(changed.groups.len(), 1);
    assert_eq!(changed.groups[0].len(), 2);
    assert_eq!(p.hits.load(Ordering::Relaxed), 2);
    assert!(changed.groups[0].iter().all(|f| f.path != root.join("two")));
}

#[test]
fn excludes_links_empty_files_and_size_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut tree = TreeArena::new(root.clone(), "test");
    for name in ["one", "two", "linked"] {
        fs::write(root.join(name), b"same").unwrap();
        add(&mut tree, name, 4);
    }
    fs::hard_link(root.join("linked"), root.join("hard")).unwrap();
    add(&mut tree, "hard", 4);
    std::os::unix::fs::symlink(root.join("one"), root.join("link")).unwrap();
    add(&mut tree, "link", 4);
    fs::write(root.join("changed"), b"new length").unwrap();
    add(&mut tree, "changed", 4);
    for name in ["empty", "empty2"] {
        fs::write(root.join(name), b"").unwrap();
        add(&mut tree, name, 0);
    }
    tree.finish_building();
    let p = Progress::default();
    let report = scan(&tree, tree.root(), true, &p).unwrap();
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.excess(), 4);
    assert_eq!(p.bytes.load(Ordering::Relaxed), 8);
    assert_eq!(report.groups[0][0].path, root.join("one"));
    assert_eq!(report.groups[0][1].path, root.join("two"));
    fs::write(root.join("one"), b"replacement").unwrap();
    assert!(!report.groups[0][0].unchanged());
    p.cancel.store(true, Ordering::Relaxed);
    assert!(scan(&tree, tree.root(), true, &p).is_err());
}
