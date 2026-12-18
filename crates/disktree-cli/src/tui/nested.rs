//! Bounded detail for the interior of a terminal tile.

use disktree_core::treemap::{Rect as Canvas, squarify};
use disktree_scanner::NodeId;
use ratatui::layout::Rect;

pub(super) fn children(
    app: &super::App,
    id: NodeId,
    area: Rect,
) -> Vec<(Rect, String)> {
    let mut result = Vec::new();
    append(app, id, area, true, &mut result);
    result
}

fn append(
    app: &super::App,
    id: NodeId,
    area: Rect,
    expand: bool,
    result: &mut Vec<(Rect, String)>,
) {
    let Some(tree) = &app.arena else {
        return;
    };
    let metric = app.active_metric();
    let entries = tree
        .child_entries(id)
        .filter(|(_, node, _)| app.options.include_hidden || !node.hidden())
        .map(|(key, node, name)| ((key, name), node.value(metric)));
    for (rect, child) in layout(area, entries) {
        let Some((key, label)) = child else {
            result.push((rect, "Other".to_owned()));
            continue;
        };
        result.push((rect, label.to_owned()));
        // Large folders can show one more generation below a three-row title.
        // Stop here for smaller tiles and singletons: no useful comparison.
        if expand
            && rect.width >= 32
            && rect.height >= 12
            && key.is_dir()
            && tree.child_count(key) > 1
        {
            let inside =
                Rect::new(rect.x, rect.y + 3, rect.width, rect.height - 3);
            append(app, key, inside, false, result);
        }
    }
}

// Keep only a handful of IDs even for directories with millions of files.
// Equal weights retain scanner order. None denotes the combined tail.
fn largest<T>(
    entries: impl IntoIterator<Item = (T, u64)>,
    limit: usize,
) -> Vec<(Option<T>, u128)> {
    let mut kept = Vec::with_capacity(limit + 1);
    let mut other = 0;
    for (key, weight) in entries {
        if weight == 0 {
            continue;
        }
        let weight = u128::from(weight);
        let pos = kept.partition_point(|&(_, w)| w >= weight);
        if pos == limit {
            other += weight;
        } else {
            kept.insert(pos, (Some(key), weight));
            if kept.len() > limit {
                other += kept.remove(limit).1;
            }
        }
    }
    if other > 0 {
        kept.push((None, other));
    }
    kept
}

fn layout<T>(
    area: Rect,
    entries: impl IntoIterator<Item = (T, u64)>,
) -> Vec<(Rect, Option<T>)> {
    let width = area.right() - area.x;
    let height = area.bottom() - area.y;
    // Leave room for two short labels; budget roughly 8x3 cells per name.
    if width < 12 || height < 4 {
        return Vec::new();
    }
    let limit = (usize::from(width) * usize::from(height) / 24).min(6);
    let kept = largest(entries, limit);
    if kept.is_empty() {
        return Vec::new();
    }
    let weights: Vec<_> =
        kept.iter().map(|&(_, weight)| weight as f64).collect();
    let canvas = Canvas::new(0., 0., f32::from(width), f32::from(height) * 2.);
    // Snap shared edges after undoing the terminal cell aspect correction.
    let x = |v: f32| area.x + (v.round() as u16).min(width);
    let y = |v: f32| area.y + ((v / 2.).round() as u16).min(height);
    let mut result = Vec::with_capacity(kept.len());
    for (tile, (key, _)) in squarify(&weights, canvas).into_iter().zip(kept) {
        let left = x(tile.x);
        let top = y(tile.y);
        let w = x(tile.right()).saturating_sub(left);
        let h = y(tile.bottom()).saturating_sub(top);
        let rect = Rect::new(left, top, w, h);
        // Separately computed floating point edges can straddle a half cell.
        if w > 0
            && h > 0
            && !result.iter().any(|&(prior, _)| rect.intersects(prior))
        {
            result.push((rect, key));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_includes_displaced_and_late_entries_without_overflow() {
        let entries = [('a', 5), ('b', 8), ('c', 0), ('d', 9), ('e', 4)];
        assert_eq!(
            largest(entries, 2),
            [(Some('d'), 9), (Some('b'), 8), (None, 9)]
        );
        assert_eq!(
            largest([(0, u64::MAX); 3], 1)[1].1,
            2 * u128::from(u64::MAX)
        );
    }

    #[test]
    fn tiny_interiors_and_empty_or_weightless_nodes_have_no_tiles() {
        let area = Rect::new(3, 5, 12, 4);
        for small in [
            Rect::default(),
            Rect::new(0, 0, 11, 8),
            Rect::new(0, 0, 40, 3),
        ] {
            assert!(layout(small, [(1, 2)]).is_empty());
        }
        assert!(layout::<u8>(area, []).is_empty());
        assert!(layout(area, [(1, 0)]).is_empty());
        assert_eq!(layout(area, [(1, 2)]), [(area, Some(1))]);
        assert_eq!(layout(area, [(1, 2), (2, 2), (3, 2)]).len(), 3);
    }

    #[test]
    fn snapped_tiles_stay_disjoint_inside_offset_interiors() {
        for area in [
            Rect::new(9, 7, 37, 13),
            Rect::new(3, 8, 15, 41),
            Rect::new(65500, 65520, 35, 15),
        ] {
            let tiles = layout(area, (1..=12).map(|n| (n, n)));
            assert_eq!(tiles.len(), 7);
            assert!(tiles.iter().any(|(_, key)| key.is_none()));
            for (i, (rect, _)) in tiles.iter().enumerate() {
                assert!(rect.width > 0 && rect.height > 0);
                assert_eq!(rect.intersection(area), *rect);
                assert!(
                    tiles[..i]
                        .iter()
                        .all(|(prior, _)| !rect.intersects(*prior))
                );
            }
        }
    }
}
