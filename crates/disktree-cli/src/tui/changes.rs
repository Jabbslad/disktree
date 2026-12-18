//! Compare the current directory with explicit, compatible local snapshots.
mod store;
#[cfg(test)]
mod tests;
mod view;
use super::{App, InputMode, KeyCode, PathBuf};
use anyhow::{Context, Result, ensure};
use disktree_scanner::{Freshness, unix_now};
use std::collections::BTreeMap;
use store::{Scope, Snapshot};

struct Change {
    name: String,
    before: Option<u64>,
    after: Option<u64>,
}
impl Change {
    fn delta(&self) -> i128 {
        i128::from(self.after.unwrap_or_default())
            - i128::from(self.before.unwrap_or_default())
    }
}
fn compare(before: &Snapshot, after: &Snapshot) -> Vec<Change> {
    let mut changes = Vec::new();
    for (name, &size) in &before.sizes {
        let current = after.sizes.get(name).copied();
        if current != Some(size) {
            changes.push(Change {
                name: name.clone(),
                before: Some(size),
                after: current,
            });
        }
    }
    for (name, &size) in &after.sizes {
        if !before.sizes.contains_key(name) {
            changes.push(Change {
                name: name.clone(),
                before: None,
                after: Some(size),
            });
        }
    }
    changes.sort_unstable_by(|a, b| {
        b.delta()
            .abs()
            .cmp(&a.delta().abs())
            .then_with(|| a.name.cmp(&b.name))
    });
    changes
}

fn capture(app: &App) -> Result<Snapshot> {
    ensure!(
        !app.scan_failed,
        "Scan failed · retry with R or restart with --fresh"
    );
    ensure!(
        !app.revalidating && app.updating_paths.is_empty(),
        "Waiting for refresh to finish…"
    );
    let tree = app.arena.as_ref().context("Waiting for scan…")?;
    let root = app.current_node_id().context("No directory selected")?;
    ensure!(
        tree.path_of(root) == app.current_path,
        "Folder no longer in scan"
    );
    ensure!(
        !tree.node(root).read_error() && app.stats.errors == 0,
        "Scan has read errors; retry before comparing"
    );
    let scanned = match app.freshness {
        Some(Freshness::Live { scanned_at }) => scanned_at,
        Some(Freshness::Fresh { oldest_at, .. }) => oldest_at,
        _ => anyhow::bail!("Scan incomplete or stale · refresh with R"),
    };
    let mut sizes = BTreeMap::new();
    let mut direct = 0u64;
    for (_, node, name) in tree.child_entries(root) {
        if !app.options.include_hidden && node.hidden() {
            continue;
        }
        ensure!(
            !node.read_error(),
            "Unreadable entry; refusing incomplete snapshot"
        );
        let bytes = node.value(app.active_metric());
        if node.is_dir() {
            ensure!(
                !node.lossy_name()
                    && !name.is_empty()
                    && sizes.insert(name.to_owned(), bytes).is_none(),
                "Cannot compare ambiguous directory names"
            );
        } else {
            direct = direct.saturating_add(bytes);
        }
    }
    sizes.insert(String::new(), direct);
    Ok(Snapshot {
        saved: unix_now(),
        scanned,
        sizes,
    })
}

#[derive(Default)]
pub(super) struct Changes {
    current: Option<Snapshot>,
    records: Vec<Snapshot>,
    baseline: usize,
    rows: Vec<Change>,
    pub(super) selected: usize,
    message: String,
    reload: bool,
    from_insights: bool,
}
impl Changes {
    pub(super) const fn invalidate(&mut self) {
        self.reload = true;
    }
    fn choose(&mut self, index: usize) {
        self.baseline = index;
        self.selected = 0;
        self.message.clear();
        self.rows = match (self.current.as_ref(), self.records.get(index)) {
            (Some(now), Some(old)) => compare(old, now),
            _ => Vec::new(),
        };
    }
    fn older_than(&mut self, days: u64, now: u64) {
        if let Some(index) = self
            .records
            .iter()
            .position(|s| now.saturating_sub(s.saved) >= days * 86_400)
        {
            self.choose(index);
        } else {
            self.message = format!(
                "No snapshot at least {days}d old · comparison unchanged"
            );
        }
    }
}

impl App {
    pub(super) fn open_changes(&mut self) {
        self.changes = Changes {
            from_insights: self.mode == InputMode::Insights,
            reload: true,
            ..Changes::default()
        };
        self.mode = InputMode::Changes;
    }
    fn load_changes(&mut self) -> Result<()> {
        let scope = Scope::from_app(self);
        let current = capture(self)?;
        let records = store::load(&scope.path()?, &scope)?;
        self.changes.records = records;
        self.changes.current = Some(current);
        self.changes.choose(
            self.changes
                .baseline
                .min(self.changes.records.len().saturating_sub(1)),
        );
        Ok(())
    }
    pub(super) fn draw_changes(&mut self, frame: &mut super::Frame<'_>) {
        if self.changes.reload {
            self.changes.reload = false;
            if let Err(e) = self.load_changes() {
                self.changes.current = None;
                self.changes.rows.clear();
                self.changes.message = e.to_string();
            }
        }
        view::draw(self, frame);
    }
    fn save_changes(&mut self) -> Result<()> {
        let scope = Scope::from_app(self);
        let mut current = self
            .changes
            .current
            .as_ref()
            .context("No complete scan to save")?
            .clone();
        current.saved = unix_now();
        let panel = &mut self.changes;
        panel.records = store::save(&scope.path()?, &scope, current)?;
        // Keep the comparison visible instead of immediately diffing against itself.
        panel.choose(usize::from(panel.records.len() > 1));
        panel.message =
            "Saved locally · use dtree --fresh to compare a later scan".into();
        Ok(())
    }
    pub(super) fn changes_key(&mut self, code: KeyCode) -> Option<PathBuf> {
        let panel = &mut self.changes;
        let last = panel.records.len().saturating_sub(1);
        match code {
            KeyCode::Esc | KeyCode::Char('q' | 'd') => {
                self.mode = if panel.from_insights {
                    InputMode::Insights
                } else {
                    InputMode::Normal
                };
                self.changes = Changes::default();
            }
            KeyCode::Char('R') => {
                panel.invalidate();
                self.updating_paths.insert(self.root_path.clone());
                return Some(self.root_path.clone());
            }
            _ if panel.current.is_none() => {}
            KeyCode::Char('s') => {
                if let Err(err) = self.save_changes() {
                    self.changes.message = format!("Save failed: {err}");
                }
            }
            KeyCode::Left => panel.choose((panel.baseline + 1).min(last)),
            KeyCode::Right => panel.choose(panel.baseline.saturating_sub(1)),
            KeyCode::Char('1') => panel.choose(0),
            KeyCode::Char('2') => panel.older_than(1, unix_now()),
            KeyCode::Char('3') => panel.older_than(7, unix_now()),
            KeyCode::Down | KeyCode::Char('j') => {
                panel.selected = (panel.selected + 1)
                    .min(panel.rows.len().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::Char('k') => {
                panel.selected = panel.selected.saturating_sub(1);
            }
            KeyCode::Enter => {
                let change = panel.rows.get(panel.selected)?;
                if change.after.is_none() || change.name.is_empty() {
                    panel.message =
                        "Only existing folders can be opened".into();
                    return None;
                }
                let path = self.current_path.join(&change.name);
                self.mode = InputMode::Normal;
                self.changes = Changes::default();
                return self.visit(path);
            }
            _ => {}
        }
        None
    }
}
