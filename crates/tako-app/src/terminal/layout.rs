//! Pane layouts for the Sessions screen (pure): the design's four split modes, the rects
//! they give for `n` panes, focus moves between neighbours, and the layout saved between runs.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How open panes share the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Layout {
    /// Side by side first, then stacked.
    #[default]
    Auto,
    /// All side by side.
    Columns,
    /// All stacked.
    Rows,
    /// One large pane, the rest stacked beside it.
    Main,
}

impl Layout {
    /// Every layout, in the order `L` cycles them.
    pub(crate) const ALL: [Self; 4] = [Self::Auto, Self::Columns, Self::Rows, Self::Main];

    /// The next layout (`L`).
    #[must_use]
    pub(crate) fn next(self) -> Self {
        let i = Self::ALL.iter().position(|l| *l == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// The segment's label.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Columns => "Columns",
            Self::Rows => "Rows",
            Self::Main => "Main",
        }
    }
}

/// A pane's place, as fractions of the pane area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    /// Left edge.
    pub(crate) x: f32,
    /// Top edge.
    pub(crate) y: f32,
    /// Width.
    pub(crate) w: f32,
    /// Height.
    pub(crate) h: f32,
}

impl Rect {
    const FULL: Self = Self {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    /// `n` equal slices side by side (`across`) or stacked.
    fn split(self, n: usize, across: bool) -> Vec<Self> {
        let n = n.max(1);
        let share = 1.0 / n as f32;
        (0..n)
            .map(|i| {
                let f = i as f32 * share;
                if across {
                    Self {
                        x: self.x + self.w * f,
                        w: self.w * share,
                        ..self
                    }
                } else {
                    Self {
                        y: self.y + self.h * f,
                        h: self.h * share,
                        ..self
                    }
                }
            })
            .collect()
    }

    fn center(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// The rects for `n` panes in `layout`, in pane order. In a `tall` window Auto stacks first and
/// then goes side by side.
#[must_use]
pub(crate) fn rects(n: usize, layout: Layout, tall: bool) -> Vec<Rect> {
    if tall && layout == Layout::Auto {
        return rects(n, layout, false)
            .into_iter()
            .map(|r| Rect {
                x: r.y,
                y: r.x,
                w: r.h,
                h: r.w,
            })
            .collect();
    }
    match n {
        0 => return Vec::new(),
        1 => return vec![Rect::FULL],
        _ => {}
    }
    match layout {
        Layout::Columns => Rect::FULL.split(n, true),
        Layout::Rows => Rect::FULL.split(n, false),
        Layout::Main => {
            let main = Rect {
                w: 0.62,
                ..Rect::FULL
            };
            let rest = Rect {
                x: 0.62,
                w: 0.38,
                ..Rect::FULL
            };
            let mut out = vec![main];
            out.extend(rest.split(n - 1, false));
            out
        }
        Layout::Auto => match n {
            2 => Rect::FULL.split(2, true),
            3 => {
                let cols = Rect::FULL.split(2, true);
                let mut out = vec![cols[0]];
                out.extend(cols[1].split(2, false));
                out
            }
            _ => {
                // Columns of two: pane i on top of pane i + c.
                let c = n.div_ceil(2);
                let cols = Rect::FULL.split(c, true);
                let mut out = vec![Rect::FULL; n];
                for (i, col) in cols.iter().enumerate() {
                    let stack = if i + c < n { 2 } else { 1 };
                    for (k, r) in col.split(stack, false).into_iter().enumerate() {
                        out[i + k * c] = r;
                    }
                }
                out
            }
        },
    }
}

/// A direction to move focus in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    /// Left.
    Left,
    /// Down.
    Down,
    /// Up.
    Up,
    /// Right.
    Right,
}

/// The pane nearest `from` in `direction`, if any: the closest centre on that side, preferring
/// panes that overlap it across the move. With none on that side, the farthest one the other way.
#[must_use]
pub(crate) fn neighbor(rects: &[Rect], from: usize, direction: Direction) -> Option<usize> {
    let at = *rects.get(from)?;
    nearest(rects, from, at, direction, false).or_else(|| {
        // Nothing on that side: go on from the other edge, in the same row or column.
        let past = match direction {
            Direction::Left => Rect {
                x: at.x + 1.0,
                ..at
            },
            Direction::Right => Rect {
                x: at.x - 1.0,
                ..at
            },
            Direction::Up => Rect {
                y: at.y + 1.0,
                ..at
            },
            Direction::Down => Rect {
                y: at.y - 1.0,
                ..at
            },
        };
        nearest(rects, from, past, direction, true)
    })
}

/// The pane nearest `at` in `direction` besides `from`; with `aligned` only one that overlaps it
/// across the move.
fn nearest(
    rects: &[Rect],
    from: usize,
    at: Rect,
    direction: Direction,
    aligned: bool,
) -> Option<usize> {
    let (cx, cy) = at.center();
    rects
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != from)
        .filter_map(|(i, r)| {
            let (x, y) = r.center();
            let (ahead, across, overlap) = match direction {
                Direction::Left => (cx - x, y - cy, r.y < at.y + at.h && at.y < r.y + r.h),
                Direction::Right => (x - cx, y - cy, r.y < at.y + at.h && at.y < r.y + r.h),
                Direction::Up => (cy - y, x - cx, r.x < at.x + at.w && at.x < r.x + r.w),
                Direction::Down => (y - cy, x - cx, r.x < at.x + at.w && at.x < r.x + r.w),
            };
            (ahead > 1e-4 && (overlap || !aligned)).then_some((i, !overlap, ahead + across.abs()))
        })
        .min_by(|a, b| {
            (a.1, a.2)
                .partial_cmp(&(b.1, b.2))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _, _)| i)
}

/// An open pane as saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedPane {
    /// The session's id.
    pub(crate) id: String,
    /// Its handle.
    pub(crate) handle: String,
    /// Opened read-only.
    #[serde(default)]
    pub(crate) watch: bool,
    /// Attached to the live stream (else only its saved screen is read).
    #[serde(default = "yes")]
    pub(crate) live: bool,
}

const fn yes() -> bool {
    true
}

/// The Sessions screen as left: open panes, layout, zoom and focus.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Saved {
    /// The open panes, in order.
    #[serde(default)]
    pub(crate) panes: Vec<SavedPane>,
    /// The layout.
    #[serde(default)]
    pub(crate) layout: Layout,
    /// Whether the focused pane filled the screen.
    #[serde(default)]
    pub(crate) zoom: bool,
    /// The focused pane.
    #[serde(default)]
    pub(crate) focus: usize,
}

impl Saved {
    /// The saved state, or the default when the file is missing or unreadable.
    #[must_use]
    pub(crate) fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .unwrap_or_default()
    }

    /// Writes the state, creating the directory.
    ///
    /// # Errors
    ///
    /// The file system's.
    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(tmp, path)
    }
}

/// Where the Sessions layout lives: beside the window state.
#[must_use]
pub(crate) fn state_file(data_dir: &Path) -> PathBuf {
    data_dir.join("app").join("sessions.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    fn close(a: &[Rect], b: &[Rect]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| {
                [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h]
                    .iter()
                    .all(|d| d.abs() < 1e-5)
            })
    }

    #[test]
    fn a_tall_window_stacks_first() {
        let r = rects(2, Layout::Auto, true);
        assert_eq!((r[0].w, r[0].h, r[1].y), (1.0, 0.5, 0.5));
        assert_eq!(
            rects(3, Layout::Columns, true),
            rects(3, Layout::Columns, false)
        );
    }

    #[test]
    fn layouts_split_like_the_design() {
        assert!(rects(0, Layout::Auto, false).is_empty());
        for l in Layout::ALL {
            assert!(close(&rects(1, l, false), &[Rect::FULL]), "{l:?}");
        }
        assert!(close(
            &rects(2, Layout::Auto, false),
            &[r(0.0, 0.0, 0.5, 1.0), r(0.5, 0.0, 0.5, 1.0)]
        ));
        assert!(close(
            &rects(3, Layout::Auto, false),
            &[
                r(0.0, 0.0, 0.5, 1.0),
                r(0.5, 0.0, 0.5, 0.5),
                r(0.5, 0.5, 0.5, 0.5)
            ]
        ));
        // Four: two columns of two, 0 over 2 and 1 over 3.
        assert!(close(
            &rects(4, Layout::Auto, false),
            &[
                r(0.0, 0.0, 0.5, 0.5),
                r(0.5, 0.0, 0.5, 0.5),
                r(0.0, 0.5, 0.5, 0.5),
                r(0.5, 0.5, 0.5, 0.5)
            ]
        ));
        // Five: the last column holds one.
        let five = rects(5, Layout::Auto, false);
        assert!(close(&five[2..3], &[r(2.0 / 3.0, 0.0, 1.0 / 3.0, 1.0)]));
        assert!(close(
            &rects(4, Layout::Columns, false),
            &[
                r(0.0, 0.0, 0.25, 1.0),
                r(0.25, 0.0, 0.25, 1.0),
                r(0.5, 0.0, 0.25, 1.0),
                r(0.75, 0.0, 0.25, 1.0)
            ]
        ));
        assert!(close(
            &rects(2, Layout::Rows, false),
            &[r(0.0, 0.0, 1.0, 0.5), r(0.0, 0.5, 1.0, 0.5)]
        ));
        assert!(close(
            &rects(3, Layout::Main, false),
            &[
                r(0.0, 0.0, 0.62, 1.0),
                r(0.62, 0.0, 0.38, 0.5),
                r(0.62, 0.5, 0.38, 0.5)
            ]
        ));
    }

    #[test]
    fn every_layout_tiles_the_area_without_overlap() {
        for n in 1..=8 {
            for l in Layout::ALL {
                let rs = rects(n, l, false);
                let area: f32 = rs.iter().map(|r| r.w * r.h).sum();
                assert!((area - 1.0).abs() < 1e-4, "{n} {l:?} {area}");
            }
        }
    }

    #[test]
    fn layout_cycles_through_all_four() {
        let mut l = Layout::Auto;
        let mut seen = vec![l];
        for _ in 0..3 {
            l = l.next();
            seen.push(l);
        }
        assert_eq!(seen, Layout::ALL);
        assert_eq!(l.next(), Layout::Auto);
    }

    #[test]
    fn focus_moves_to_the_neighbour() {
        // 0 1
        // 2 3
        let rs = rects(4, Layout::Auto, false);
        assert_eq!(neighbor(&rs, 0, Direction::Right), Some(1));
        assert_eq!(neighbor(&rs, 0, Direction::Down), Some(2));
        assert_eq!(neighbor(&rs, 3, Direction::Left), Some(2));
        assert_eq!(neighbor(&rs, 3, Direction::Up), Some(1));
        // Past the edge it goes on from the other side of the same row or column.
        assert_eq!(neighbor(&rs, 0, Direction::Left), Some(1));
        assert_eq!(neighbor(&rs, 0, Direction::Up), Some(2));
        assert_eq!(neighbor(&rs, 3, Direction::Right), Some(2));
        assert_eq!(neighbor(&rs, 3, Direction::Down), Some(1));
        let row = rects(4, Layout::Columns, false);
        assert_eq!(neighbor(&row, 3, Direction::Right), Some(0));
        assert_eq!(neighbor(&row, 0, Direction::Left), Some(3));
        assert_eq!(neighbor(&row, 0, Direction::Down), None);
        // Main: from the big pane right goes to the top of the stack.
        let rs = rects(3, Layout::Main, false);
        assert_eq!(neighbor(&rs, 0, Direction::Right), Some(1));
        assert_eq!(neighbor(&rs, 2, Direction::Left), Some(0));
        assert_eq!(neighbor(&rs, 1, Direction::Down), Some(2));
        assert_eq!(neighbor(&rs, 9, Direction::Down), None);
    }

    #[test]
    fn saved_layout_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = state_file(dir.path());
        assert_eq!(Saved::load(&path), Saved::default());
        let saved = Saved {
            panes: vec![
                SavedPane {
                    id: "s1".into(),
                    handle: "nova@A-1".into(),
                    watch: false,
                    live: true,
                },
                SavedPane {
                    id: "s2".into(),
                    handle: "atlas@A-1".into(),
                    watch: true,
                    live: false,
                },
            ],
            layout: Layout::Main,
            zoom: true,
            focus: 1,
        };
        saved.save(&path).unwrap();
        assert_eq!(Saved::load(&path), saved);
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(Saved::load(&path), Saved::default());
    }
}
