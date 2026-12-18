//! Selection-independent terminal geometry, including nested directory labels.

use std::cell::RefCell;
use std::rc::Rc;

use disktree_core::treemap::{Rect as Canvas, squarify};
use disktree_scanner::NodeId;
use ratatui::layout::Rect;

use super::{App, nested};

pub(super) struct Tile {
    pub(super) rect: Rect,
    pub(super) index: Option<usize>,
    pub(super) bytes: u64,
    pub(super) share: f64,
    pub(super) children: Vec<(Rect, String)>,
}

#[derive(Default)]
pub(super) struct MosaicCache(RefCell<Option<Cached>>);

struct Cached {
    generation: u64,
    area: Rect,
    total: u128,
    // Keep membership independent of whether a sub-cell tile rounded away.
    indices: Vec<usize>,
    tiles: Rc<Vec<Tile>>,
}

impl MosaicCache {
    pub(super) fn layout(
        &self,
        app: &App,
        kids: &[NodeId],
        area: Rect,
        generation: u64,
    ) -> Rc<Vec<Tile>> {
        let Some(tree) = &app.arena else {
            return Rc::default();
        };
        let metric = app.active_metric();
        let cached = app.view.sizes();
        let size = |i: usize| {
            cached.as_ref().map_or_else(
                || tree.node(kids[i]).value(metric),
                |(sizes, _)| sizes[i],
            )
        };
        let mut slot = self.0.borrow_mut();
        if let Some(entry) = &*slot {
            if entry.generation != generation || entry.area != area {
                *slot = None;
            } else if app.selected >= kids.len()
                || entry.indices.contains(&app.selected)
            {
                return Rc::clone(&entry.tiles);
            }
        }
        let entry = slot.get_or_insert_with(|| {
            // Budget about 12x4 cells per label, even in fullscreen mode.
            let limit = (usize::from(area.width) * usize::from(area.height)
                / 48)
                .clamp(3, 40);
            let (total, indices) = largest((0..kids.len()).map(size), limit);
            Cached {
                generation,
                area,
                total,
                indices,
                tiles: Rc::default(),
            }
        });
        // Only the last (smallest) slot ever rotates. Moving back to a
        // represented entry therefore leaves the previous layout intact.
        if app.selected < kids.len()
            && !entry.indices.contains(&app.selected)
            && let Some(last) = entry.indices.last_mut()
        {
            *last = app.selected;
        }
        let mut order = entry.indices.clone();
        // Squarify breaks ties by input order, not by selection or rank.
        order.sort_unstable();
        let mut weights: Vec<_> =
            order.iter().map(|&i| u128::from(size(i))).collect();
        let rest = entry.total - weights.iter().sum::<u128>();
        if rest > 0 {
            weights.push(rest);
        }
        entry.tiles = Rc::new(geometry(
            area,
            &order,
            &weights,
            entry.total,
            |i, interior| {
                let id = kids[i];
                if tree.node(id).is_dir() {
                    nested::children(app, id, interior)
                } else {
                    Vec::new()
                }
            },
        ));
        Rc::clone(&entry.tiles)
    }
}

// Bound scratch space by screen density, not directory size. Insert after
// ties so equally sized entries retain their visible-list priority.
fn largest(
    sizes: impl Iterator<Item = u64>,
    limit: usize,
) -> (u128, Vec<usize>) {
    let mut ranked: Vec<(usize, u64)> = Vec::with_capacity(limit + 1);
    let mut total = 0;
    for (index, bytes) in sizes.enumerate() {
        total += u128::from(bytes);
        if ranked.len() == limit && ranked[limit - 1].1 >= bytes {
            continue;
        }
        let at = ranked.partition_point(|&(_, weight)| weight >= bytes);
        ranked.insert(at, (index, bytes));
        ranked.truncate(limit);
    }
    (total, ranked.into_iter().map(|(index, _)| index).collect())
}

fn geometry(
    area: Rect,
    order: &[usize],
    weights: &[u128],
    total: u128,
    children: impl Fn(usize, Rect) -> Vec<(Rect, String)>,
) -> Vec<Tile> {
    let width = area.right() - area.x;
    let height = area.bottom() - area.y;
    if total == 0 || width == 0 || height == 0 {
        return Vec::new();
    }
    let values: Vec<_> = weights.iter().map(|&bytes| bytes as f64).collect();
    // Glyphs are twice as tall as wide. Round shared edges, never extents.
    let canvas = Canvas::new(0., 0., f32::from(width), f32::from(height) * 2.);
    let x = |v: f32| area.x + (v.round() as u16).min(width);
    let y = |v: f32| area.y + ((v / 2.).round() as u16).min(height);
    let mut tiles = Vec::with_capacity(weights.len());
    for (rank, tile) in squarify(&values, canvas).into_iter().enumerate() {
        let left = x(tile.x);
        let top = y(tile.y);
        let w = x(tile.right()).saturating_sub(left);
        let h = y(tile.bottom()).saturating_sub(top);
        if w == 0 || h == 0 {
            continue;
        }
        let index = order.get(rank).copied();
        // Reserve four header rows only when a nested map will fit.
        let labels = if w >= 15
            && h >= 8
            && let Some(i) = index
        {
            children(i, Rect::new(left, top + 4, w, h - 4))
        } else {
            Vec::new()
        };
        tiles.push(Tile {
            rect: Rect::new(left, top, w, h),
            index,
            bytes: u64::try_from(weights[rank]).unwrap_or(u64::MAX),
            share: values[rank] / total as f64 * 100.,
            children: labels,
        });
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;
    use disktree_scanner::{
        ActiveStorageMode, NodeFlags, NodeKind, ScanOptions, TreeArena,
    };

    fn fixture() -> (App, Vec<NodeId>) {
        let mut app = App::new(
            "/demo".into(),
            ScanOptions::default(),
            ActiveStorageMode::Persistent,
            None,
            None,
        );
        let mut tree = TreeArena::new(app.root_path.clone(), "demo");
        let kids = (0..6)
            .map(|i| {
                tree.add_child(
                    tree.root(),
                    &i.to_string(),
                    NodeKind::File,
                    512,
                    512,
                    0,
                    NodeFlags::new(NodeKind::File),
                )
            })
            .collect();
        tree.finish_building();
        app.arena = Some(tree.into());
        (app, kids)
    }

    #[test]
    fn only_a_new_tail_selection_rotates_the_last_slot() {
        let (mut app, kids) = fixture();
        let cache = MosaicCache::default();
        let area = Rect::new(2, 6, 18, 8);
        let first = cache.layout(&app, &kids, area, 1);
        assert_eq!(
            first.iter().map(|t| t.index).collect::<Vec<_>>(),
            [Some(0), Some(1), Some(2), None]
        );
        app.selected = 1;
        assert!(Rc::ptr_eq(&first, &cache.layout(&app, &kids, area, 1)));
        app.selected = 5;
        let pinned = cache.layout(&app, &kids, area, 1);
        assert!(pinned.iter().any(|t| t.index == Some(5)));
        assert_eq!(
            pinned.iter().find(|t| t.index.is_none()).unwrap().bytes,
            1536
        );
        for selected in [5, 0, 5] {
            app.selected = selected;
            assert!(Rc::ptr_eq(&pinned, &cache.layout(&app, &kids, area, 1)));
        }
    }

    #[test]
    fn resize_and_generation_invalidate_geometry() {
        let (app, kids) = fixture();
        let cache = MosaicCache::default();
        let small = cache.layout(&app, &kids, Rect::new(0, 0, 18, 8), 1);
        let area = Rect::new(4, 7, 48, 16);
        let large = cache.layout(&app, &kids, area, 1);
        assert!(!Rc::ptr_eq(&small, &large));
        assert_eq!(large.len(), kids.len());
        for tile in large.iter() {
            assert_eq!(tile.rect.intersection(area), tile.rect);
        }
        assert!(!Rc::ptr_eq(&large, &cache.layout(&app, &kids, area, 2)));
    }

    #[test]
    fn empty_weightless_and_zero_area_maps_have_no_tiles() {
        let (app, kids) = fixture();
        let cache = MosaicCache::default();
        let area = Rect::new(0, 0, 30, 12);
        assert!(cache.layout(&app, &[], area, 1).is_empty());
        assert!(cache.layout(&app, &kids, Rect::default(), 2).is_empty());
        assert!(
            geometry(area, &[0], &[0], 0, |_, _| unreachable!()).is_empty()
        );
    }
}
