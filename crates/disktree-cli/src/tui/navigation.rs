use crossterm::event::KeyCode;
use ratatui::layout::Rect;

/// Return the selection index across the requested edge, without wrapping.
pub(super) fn neighbor(
    tiles: &[(Rect, usize)],
    selected: usize,
    direction: KeyCode,
) -> Option<usize> {
    let &(source, _) = tiles
        .iter()
        .find(|&&(rect, index)| index == selected && !rect.is_empty())?;

    // Widen before computing exclusive ends. Even squared distances between
    // opposite extremes of u16 rectangles fit comfortably in i64.
    let bounds = |rect: Rect| {
        let x = i64::from(rect.x);
        let y = i64::from(rect.y);
        let right = x + i64::from(rect.width);
        let bottom = y + i64::from(rect.height);
        match direction {
            KeyCode::Right => Some((x, right, y, bottom)),
            KeyCode::Left => Some((-right, -x, y, bottom)),
            KeyCode::Down => Some((y, bottom, x, right)),
            KeyCode::Up => Some((-bottom, -y, x, right)),
            _ => None,
        }
    };
    let (_, edge, low, high) = bounds(source)?;
    tiles
        .iter()
        .filter_map(|&(rect, index)| {
            if index == selected || rect.is_empty() {
                return None;
            }
            let (start, _, near, far) = bounds(rect)?;
            let forward = start - edge;
            if forward < 0 {
                return None;
            }

            // Prefer shared rows/columns over diagonal jumps. Among equally
            // close tiles, favor a wider overlap, then a smaller center offset.
            let overlap = high.min(far) - low.max(near);
            let sideways = (-overlap).max(0);
            let distance = forward * forward + sideways * sideways;
            let offset = (low + high - near - far).abs();
            Some((overlap <= 0, distance, -overlap, offset, index))
        })
        .min()
        .map(|rank| rank.4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_return_selection_indices_not_positions() {
        let tiles = [
            (Rect::new(4, 4, 4, 4), 57),
            (Rect::new(8, 4, 4, 4), 81),
            (Rect::new(4, 0, 4, 4), 33),
            (Rect::new(0, 4, 4, 4), 19),
            (Rect::new(4, 8, 4, 4), 92),
        ];
        assert_eq!(neighbor(&tiles, 57, KeyCode::Right), Some(81));
        assert_eq!(neighbor(&tiles, 57, KeyCode::Up), Some(33));
        assert_eq!(neighbor(&tiles, 57, KeyCode::Left), Some(19));
        assert_eq!(neighbor(&tiles, 57, KeyCode::Down), Some(92));
        assert_eq!(neighbor(&tiles, 19, KeyCode::Left), None);
    }

    #[test]
    fn prefers_alignment_then_proximity_then_shared_edge() {
        let tiles = [
            (Rect::new(0, 0, 6, 8), 1),
            (Rect::new(6, 8, 2, 1), 2),
            (Rect::new(8, 0, 2, 2), 3),
            (Rect::new(8, 2, 2, 6), 4),
            (Rect::new(10, 0, 2, 8), 5),
        ];
        assert_eq!(neighbor(&tiles, 1, KeyCode::Right), Some(4));
        assert_eq!(neighbor(&tiles[..2], 1, KeyCode::Right), Some(2));
    }

    #[test]
    fn ties_are_stable_across_draw_orders() {
        let mut tiles = [
            (Rect::new(0, 0, 6, 2), 40),
            (Rect::new(0, 2, 3, 2), 20),
            (Rect::new(3, 2, 3, 2), 10),
        ];
        assert_eq!(neighbor(&tiles, 40, KeyCode::Down), Some(10));
        tiles.reverse();
        assert_eq!(neighbor(&tiles, 40, KeyCode::Down), Some(10));
    }

    #[test]
    fn ignores_empty_tiles_and_invalid_requests() {
        let tiles = [
            (Rect::new(0, 0, 1, 1), 1),
            (Rect::new(1, 0, 0, 1), 2),
            (Rect::new(1, 0, 1, 0), 3),
        ];
        assert_eq!(neighbor(&[], 1, KeyCode::Right), None);
        assert_eq!(neighbor(&tiles, 4, KeyCode::Right), None);
        assert_eq!(neighbor(&tiles, 1, KeyCode::Enter), None);
        assert_eq!(neighbor(&tiles, 1, KeyCode::Right), None);
        assert_eq!(neighbor(&tiles, 2, KeyCode::Left), None);
    }

    #[test]
    fn distant_corners_do_not_overflow() {
        let tiles = [
            (Rect::new(0, 0, 1, 1), 0),
            (Rect::new(u16::MAX - 1, u16::MAX - 1, 1, 1), usize::MAX),
        ];
        assert_eq!(neighbor(&tiles, 0, KeyCode::Down), Some(usize::MAX));
        assert_eq!(neighbor(&tiles, usize::MAX, KeyCode::Left), Some(0));
    }
}
