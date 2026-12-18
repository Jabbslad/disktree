use super::super::{
    Frame, Rect,
    explorer::{fill, text},
    human_bytes,
};
use super::{App, Kind, Ordering, rules::DAY};

impl App {
    pub(in crate::tui) fn draw_advisor(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let buf = frame.buffer_mut();
        let p = self.palette;
        let (width, height) = (area.width, area.height);
        fill(buf, area, p.bg);
        if width < 48 || height < 18 {
            if !area.is_empty() {
                text(
                    buf,
                    0,
                    0,
                    width,
                    "Advisor needs 48×18 · Esc back",
                    p.mint,
                );
            }
            return;
        }
        let room = width - 4;
        let panel = &self.advisor;
        text(buf, 2, 0, 18, "◆ CLEANUP ADVISOR", p.mint);
        text(
            buf,
            22,
            0,
            width - 24,
            &self.current_path.display().to_string(),
            p.fg,
        );
        text(
            buf,
            2,
            height - 1,
            room,
            if width >= 84 {
                "←→ category   ↑↓ item   Enter inspect   u duplicates   r update   Esc back"
            } else {
                "←→ group  ↑↓ item  Enter show  u dup  Esc"
            },
            p.mint,
        );
        let dup = match panel.duplicates {
            None => "u  Check duplicates separately · reads file contents"
                .to_owned(),
            Some((0, _)) => "Duplicates · no verified matches".to_owned(),
            Some((groups, size)) => format!(
                "Duplicates  ·  {groups} group{}  ·  {} extra logical content (separate)",
                if groups == 1 { "" } else { "s" },
                human_bytes(size)
            ),
        };
        text(buf, 2, height - 3, room, &dup, p.dim);
        if let Some(job) = &panel.job {
            text(
                buf,
                2,
                3,
                room,
                &format!(
                    "Checking {} entries · Esc cancels",
                    job.progress.examined.load(Ordering::Relaxed)
                ),
                p.fg,
            );
            return;
        }
        let (Some(report), Some(tree)) = (&panel.report, &self.arena) else {
            text(buf, 2, 3, room, &panel.note, p.dim);
            return;
        };
        let all = &report.buckets[0];
        let metric = if self.options.apparent_size {
            "apparent"
        } else {
            "allocated"
        };
        let summary = if self.stats.errors > 0 || report.skipped > 0 {
            format!(
                "{} to review · incomplete results (errors or skipped entries)",
                human_bytes(all.total)
            )
        } else {
            format!(
                "{} {metric}  ·  {} candidate{}  ·  not guaranteed savings",
                human_bytes(all.total),
                all.count,
                if all.count == 1 { "" } else { "s" }
            )
        };
        text(buf, 2, 2, room, &summary, p.fg);
        if all.count == 0 {
            text(
                buf,
                2,
                5,
                room,
                "No candidates matched the current rules.",
                p.dim,
            );
            return;
        }
        let split = width >= 92 && height >= 24;
        let x = if split { 40 } else { 2 };
        let list_width = width - x - 2;
        let kind = report.visible().nth(panel.group).unwrap_or(Kind::All);
        let bucket = &report.buckets[kind as usize];
        if split {
            text(buf, 2, 4, 35, "CATEGORIES                  SIZE", p.dim);
            let step = if height >= 35 { 2 } else { 1 };
            let largest = report.buckets[1..]
                .iter()
                .map(|b| b.total)
                .max()
                .unwrap_or(1)
                .max(1);
            for (i, key) in report.visible().enumerate() {
                let y = 6 + i as u16 * step;
                let group = &report.buckets[key as usize];
                let action = crate::tui::interface::Action::Group(i);
                self.ui.hit(Rect::new(2, y, 35, 1), action);
                if self.ui.hovered(action) {
                    fill(buf, Rect::new(2, y, 35, 1), p.line);
                }
                if key == kind {
                    fill(buf, Rect::new(2, y, 35, 1), p.colors[0].1);
                    text(buf, 2, y, 1, "›", p.mint);
                }
                text(
                    buf,
                    4,
                    y,
                    15,
                    key.label(),
                    if key == kind { p.mint } else { p.fg },
                );
                let len = if key == Kind::All {
                    0
                } else {
                    (6. * group.total as f64 / largest as f64).ceil() as usize
                };
                text(
                    buf,
                    20,
                    y,
                    6,
                    &"━".repeat(len),
                    p.colors[key as usize % 8].0,
                );
                text(
                    buf,
                    27,
                    y,
                    10,
                    &format!("{:>10}", human_bytes(group.total)),
                    p.fg,
                );
            }
        }
        self.ui.arrows(x, 4, kind.label().len() as u16 + 4);
        let heading = format!(
            "‹ {} ›  ·  {}/{}",
            kind.label(),
            bucket.items.len(),
            bucket.count
        );
        text(buf, x, 4, list_width - 12, &heading, p.mint);
        let method = if list_width >= 64 { 14 } else { 0 };
        if method > 0 {
            text(buf, width - 27, 4, 12, "REVIEW VIA", p.dim);
        }
        text(buf, width - 13, 4, 11, "       SIZE", p.dim);
        let count = usize::from(height - 14);
        let first = panel
            .row
            .saturating_sub(count / 2)
            .min(bucket.items.len().saturating_sub(count));
        for (i, item) in bucket.items.iter().enumerate().skip(first).take(count)
        {
            let y = 6 + (i - first) as u16;
            self.mouse_row(buf, Rect::new(x, y, list_width, 1), i);
            if i == panel.row {
                fill(buf, Rect::new(x, y, list_width, 1), p.colors[0].1);
                text(buf, x, y, 1, "›", p.mint);
            }
            let path = tree.path_of(item.id);
            let path = path.strip_prefix(&self.current_path).unwrap_or(&path);
            text(
                buf,
                x + 2,
                y,
                list_width - 15 - method,
                &path.display().to_string(),
                if i == panel.row { p.mint } else { p.fg },
            );
            if method > 0 {
                let via = match item.kind {
                    Kind::Models => "Model tool",
                    Kind::Packages => "Package mgr",
                    Kind::Build | Kind::Dependencies => "Project",
                    Kind::Trash => "Trash",
                    Kind::Caches => "App",
                    Kind::Renders => "ComfyUI",
                    _ => "Explorer",
                };
                text(
                    buf,
                    width - 27,
                    y,
                    12,
                    via,
                    p.colors[item.kind as usize % 8].0,
                );
            }
            text(
                buf,
                width - 13,
                y,
                11,
                &format!("{:>11}", human_bytes(item.bytes)),
                p.fg,
            );
        }
        if let Some(item) = bucket.items.get(panel.row) {
            let (why, tip) = item.kind.guidance();
            let age = item
                .age
                .filter(|_| !item.id.is_dir())
                .map_or_else(String::new, |secs| {
                    format!("  ·  modified {}d ago", secs / DAY)
                });
            text(
                buf,
                2,
                height - 7,
                room,
                &format!("{}{}", item.kind.label(), age),
                p.colors[2].0,
            );
            text(buf, 2, height - 6, room, why, p.fg);
            text(buf, 2, height - 5, room, tip, p.dim);
        }
    }
}
