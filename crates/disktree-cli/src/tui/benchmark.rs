//! In-memory Explorer timings. Run the ignored test with `--nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use disktree_scanner::{
    ActiveStorageMode, Freshness, Metric, NodeFlags, NodeKind, ScanEvent,
    ScanOptions, ScanSnapshot, ScanStats, SpaceInfo, TreeArena,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::App;

fn sample_app(children: u64) -> App {
    let root = PathBuf::from("/demo");
    let mut arena = TreeArena::new(root.clone(), "demo");
    for i in 0..children {
        let bytes = (i + 1) * 4096;
        arena.add_child(
            arena.root(),
            &format!("file-{i:06}.bin"),
            NodeKind::File,
            bytes,
            bytes,
            100,
            NodeFlags::new(NodeKind::File),
        );
    }
    arena.finish_building();
    arena.aggregate(true, true);
    arena.sort_children(Metric::Bytes);

    let mut app = App::new(
        root,
        ScanOptions::default(),
        ActiveStorageMode::Persistent,
        None,
        Some(SpaceInfo {
            important_available: None,
            total: 40_000_000_000_000,
            free: 16_000_000_000_000,
            available: 14_000_000_000_000,
        }),
    );
    app.apply_event(ScanEvent::Snapshot(ScanSnapshot {
        arena: Arc::new(arena),
        freshness: Freshness::Live { scanned_at: 100 },
        stats: ScanStats::default(),
        storage_mode: ActiveStorageMode::Persistent,
        fallback_reason: None,
    }));
    app
}

fn micros_per_iteration(mut step: impl FnMut(usize)) -> f64 {
    const ITERATIONS: u16 = 20;
    // Warm both alternating states, ending where the timed loop starts.
    step(0);
    step(1);
    let start = Instant::now();
    for i in 0..ITERATIONS {
        step(usize::from(i % 2));
    }
    start.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(ITERATIONS)
}

#[test]
#[ignore = "manual Explorer performance comparison"]
fn benchmark_explorer() {
    for children in [100, 1_000, 10_000, 100_000] {
        let mut app = sample_app(children);
        let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
        let keys = micros_per_iteration(|phase| {
            let code = KeyCode::Char(['j', 'k'][phase]);
            let _ = app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
            terminal.draw(|frame| app.draw(frame)).unwrap();
        });
        let hover = micros_per_iteration(|phase| {
            // Avoid the selected row, whose styling takes precedence.
            app.pointer.hover = Some(phase + 1);
            terminal.draw(|frame| app.draw(frame)).unwrap();
        });
        println!(
            "{children} children: j/k + draw {keys:.2} µs/iter, \
             hover + draw {hover:.2} µs/iter"
        );
    }
}
