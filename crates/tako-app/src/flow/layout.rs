//! Where a workflow's stages and paths go: pure geometry, for any graph.
//!
//! Each lane has units (a stage, or a parallel group of them) and links between units. The
//! units the pass links chain together are the main line. A unit only a failure or a named
//! result reaches sits beside the one that leads to it. A link that skips units or goes back
//! along the main line runs in the lane's margin.
//!
//! Everything is computed along the flow (`u`) and across it (`v`), and turned into x and y at
//! the end, so running across the window and down it are one piece of code.

/// Which way the flow runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Direction {
    /// Left to right.
    #[default]
    Across,
    /// Top to bottom.
    Down,
}

/// A stage's box.
pub(crate) const NODE: (f32, f32) = (168.0, 54.0);
/// A lane's padding.
const PAD: f32 = 14.0;
/// A lane's heading.
pub(crate) const HEAD: f32 = 40.0;
/// Between lanes.
const LANE_GAP: f32 = 16.0;
/// How far a parallel group's frame is outside its stages.
const FRAME: f32 = 7.0;
/// Between the tracks of links that run in a margin.
const TRACK: f32 = 18.0;
/// The room a label takes beside a link.
const LABEL: f32 = 60.0;
/// The room a label over a link takes.
const WIDE: f32 = 88.0;
/// How round a link's corners are.
const CORNER: f32 = 8.0;

/// A place, in x and y.
pub(crate) type At = (f32, f32);

/// A box.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Rect {
    /// Left.
    pub(crate) x: f32,
    /// Top.
    pub(crate) y: f32,
    /// Width.
    pub(crate) w: f32,
    /// Height.
    pub(crate) h: f32,
}

/// A stage or a parallel group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unit {
    /// Its nodes, by their number in the whole graph.
    pub(crate) nodes: Vec<usize>,
    /// Whether it is a parallel group, framed even with one node.
    pub(crate) group: bool,
}

/// A path from one unit to another of its lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Link {
    /// Where from, by unit.
    pub(crate) from: usize,
    /// Where to, by unit.
    pub(crate) to: usize,
    /// Taken when `from` passes: these make the main line.
    pub(crate) pass: bool,
}

/// One workspace's units and links.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Lane {
    /// In stage order, the first one first.
    pub(crate) units: Vec<Unit>,
    /// Every link.
    pub(crate) links: Vec<Link>,
}

/// One step of a wire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Seg {
    /// Straight to a place.
    Line(At),
    /// Curved to a place, by two control points.
    Curve(At, At, At),
}

/// Where a wire's words go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Label {
    /// Its box.
    pub(crate) rect: Rect,
    /// Which edge its words keep to.
    pub(crate) side: Side,
}

/// The edge a label's words keep to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// Left.
    Left,
    /// In the middle, over the wire.
    Over,
    /// In the middle.
    Middle,
    /// Right.
    Right,
}

/// One drawn line of a link: a group's link has one for each of its nodes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wire {
    /// The lane.
    pub(crate) lane: usize,
    /// The link, by its number in the lane.
    pub(crate) link: usize,
    /// The node it leaves, when it leaves one and not a whole group.
    pub(crate) from: Option<usize>,
    /// The node it reaches, when it reaches one and not a whole group.
    pub(crate) to: Option<usize>,
    /// Its start.
    pub(crate) start: At,
    /// Its steps.
    pub(crate) segs: Vec<Seg>,
    /// The way its arrow points: one of the four axes.
    pub(crate) head: At,
    /// Where its words go, on the link's first wire.
    pub(crate) label: Option<Label>,
}

impl Wire {
    /// Where it ends.
    pub(crate) fn end(&self) -> At {
        self.segs.last().map_or(self.start, |s| match s {
            Seg::Line(p) | Seg::Curve(p, _, _) => *p,
        })
    }
}

/// A graph with everything placed.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Plan {
    /// Its size.
    pub(crate) size: At,
    /// The lanes' panels.
    pub(crate) lanes: Vec<Rect>,
    /// The nodes, by number.
    pub(crate) nodes: Vec<Rect>,
    /// The frames of parallel groups.
    pub(crate) frames: Vec<Rect>,
    /// The lines.
    pub(crate) wires: Vec<Wire>,
}

/// Where a unit is, along (`u`) and across (`v`) the flow.
#[derive(Debug, Clone, Copy, Default)]
struct Spot {
    rank: usize,
    /// 0 on the main line, 1 and up beside it.
    side: usize,
}

/// Each unit's rank and side.
fn spots(lane: &Lane) -> Vec<Spot> {
    let mut found: Vec<Option<Spot>> = vec![None; lane.units.len()];
    let pass = |from: usize| {
        lane.links
            .iter()
            .find(|l| l.pass && l.from == from)
            .map(|l| l.to)
    };
    let chain = |found: &mut Vec<Option<Spot>>, first: usize, rank: usize, side: usize| {
        let (mut at, mut rank) = (Some(first), rank);
        while let Some(u) = at.filter(|u| found.get(*u).is_some_and(Option::is_none)) {
            found[u] = Some(Spot { rank, side });
            rank += 1;
            at = pass(u);
        }
    };
    chain(&mut found, 0, 0, 0);
    // What the main line leads to on a failure or a result sits beside it.
    while let Some((to, rank)) = lane.links.iter().find_map(|l| {
        let from = (*found.get(l.from)?)?;
        found.get(l.to)?.is_none().then_some((l.to, from.rank))
    }) {
        let side = 1 + found
            .iter()
            .flatten()
            .filter(|s| s.rank == rank)
            .map(|s| s.side)
            .max()
            .unwrap_or(0);
        chain(&mut found, to, rank, side);
    }
    // Nothing leads to the rest: they close the main line.
    let mut next = found
        .iter()
        .flatten()
        .map(|s| s.rank + 1)
        .max()
        .unwrap_or(0);
    found
        .into_iter()
        .map(|s| {
            s.unwrap_or_else(|| {
                next += 1;
                Spot {
                    rank: next - 1,
                    side: 0,
                }
            })
        })
        .collect()
}

/// The sizes of one direction, along and across the flow.
struct Scale {
    down: bool,
    /// A node, along and across.
    node: (f32, f32),
    /// Between ranks.
    rank: f32,
    /// Between a group's nodes.
    group: f32,
    /// Between the main line and what sits beside it.
    side: f32,
}

impl Scale {
    fn new(dir: Direction) -> Self {
        match dir {
            Direction::Across => Self {
                down: false,
                node: NODE,
                rank: 38.0,
                group: 12.0,
                side: 46.0,
            },
            Direction::Down => Self {
                down: true,
                node: (NODE.1, NODE.0),
                rank: 30.0,
                group: 14.0,
                side: 66.0,
            },
        }
    }

    /// `n` nodes beside each other, across the flow.
    #[allow(clippy::cast_precision_loss)] // A group has a handful of nodes.
    fn breadth(&self, n: usize) -> f32 {
        let n = n.max(1) as f32;
        n * self.node.1 + (n - 1.0) * self.group
    }
}

/// A box along and across the flow: start, end, near, far.
#[derive(Debug, Clone, Copy, Default)]
struct Span {
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
}

impl Span {
    fn mid(&self) -> f32 {
        f32::midpoint(self.v0, self.v1)
    }
}

/// One lane placed from its own corner, before it is turned into x and y.
struct Placed {
    nodes: Vec<(usize, Span)>,
    frames: Vec<Span>,
    wires: Vec<Wire>,
    /// Its extent along and across.
    size: (f32, f32),
}

/// Straight steps through `points` with round corners.
pub(crate) fn rounded(points: &[At]) -> (At, Vec<Seg>) {
    let mut segs = Vec::new();
    for i in 1..points.len() {
        let (a, b) = (points[i - 1], points[i]);
        let Some(c) = points.get(i + 1) else {
            segs.push(Seg::Line(b));
            break;
        };
        let near = |to: At| {
            let (dx, dy) = (to.0 - b.0, to.1 - b.1);
            let len = dx.hypot(dy).max(f32::EPSILON);
            let r = CORNER.min(len / 2.0);
            (b.0 + dx / len * r, b.1 + dy / len * r)
        };
        segs.push(Seg::Line(near(a)));
        segs.push(Seg::Curve(near(*c), b, b));
    }
    (points[0], segs)
}

#[allow(clippy::cast_precision_loss)] // Ranks, sides and tracks are a handful.
#[allow(clippy::too_many_lines)] // One pass over one lane's links, by the way each is drawn.
fn place(lane: &Lane, s: &Scale) -> Placed {
    let spots = spots(lane);
    let main = spots
        .iter()
        .zip(&lane.units)
        .filter(|(p, _)| p.side == 0)
        .map(|(_, u)| s.breadth(u.nodes.len()))
        .fold(s.node.1, f32::max);
    // The links along the main line that don't go to the next unit run before it, the others
    // that can't be a short line after everything.
    let short = |l: &Link| {
        let (a, b) = (spots[l.from], spots[l.to]);
        if a.side == b.side && b.rank == a.rank + 1 {
            return true;
        }
        a.rank == b.rank && a.side + b.side == 1
    };
    let on_main = |l: &Link| spots[l.from].side == 0 && spots[l.to].side == 0;
    let count = |main: bool| {
        lane.links
            .iter()
            .filter(|l| !short(l) && on_main(l) == main)
            .count() as f32
    };
    // Words sit in the middle of their wire: half of them stays clear of the stages and their
    // frames, the other half may reach into the lane's padding.
    let words = if s.down { WIDE / 2.0 } else { 8.0 };
    let clear = FRAME + words + 2.0;
    let reach = (words - PAD + 2.0).max(6.0);
    let margin = |n: f32| {
        if n > 0.0 {
            clear + (n - 1.0) * TRACK + reach
        } else {
            0.0
        }
    };
    let (before, after) = (margin(count(true)), margin(count(false)));

    // How far across each side goes, from the main line's far edge.
    let sides = spots.iter().map(|p| p.side).max().unwrap_or(0);
    let mut side_at = vec![before; sides + 1];
    let mut edge = before + main;
    for (side, start) in side_at.iter_mut().enumerate().skip(1) {
        *start = edge + s.side;
        let wide = spots
            .iter()
            .zip(&lane.units)
            .filter(|(p, _)| p.side == side)
            .map(|(_, u)| s.breadth(u.nodes.len()))
            .fold(s.node.1, f32::max);
        edge = *start + wide;
    }

    let mut nodes = Vec::new();
    let mut frames = Vec::new();
    // Each unit's own box: its node, or the frame around its group.
    let mut boxes = Vec::new();
    let mut spans: Vec<Vec<(usize, Span)>> = Vec::new();
    for (unit, p) in lane.units.iter().zip(&spots) {
        let u0 = p.rank as f32 * (s.node.0 + s.rank);
        let wide = s.breadth(unit.nodes.len());
        let room = if p.side == 0 { main } else { wide };
        let v0 = side_at[p.side] + (room - wide) / 2.0;
        let mine: Vec<(usize, Span)> = unit
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let v = v0 + i as f32 * (s.node.1 + s.group);
                let span = Span {
                    u0,
                    u1: u0 + s.node.0,
                    v0: v,
                    v1: v + s.node.1,
                };
                (*n, span)
            })
            .collect();
        let mut whole = Span {
            u0,
            u1: u0 + s.node.0,
            v0,
            v1: v0 + wide,
        };
        if unit.group {
            whole = Span {
                u0: whole.u0 - FRAME,
                u1: whole.u1 + FRAME,
                v0: whole.v0 - FRAME,
                v1: whole.v1 + FRAME,
            };
            frames.push(whole);
        }
        nodes.extend(mine.iter().copied());
        spans.push(mine);
        boxes.push(whole);
    }

    let mut wires: Vec<Wire> = Vec::new();
    let mut put = |link: usize, line: (At, Vec<Seg>), head: At, label: Option<Label>| {
        wires.push(Wire {
            lane: 0,
            link,
            from: None,
            to: None,
            start: line.0,
            segs: line.1,
            head,
            label,
        });
        wires.len() - 1
    };
    let mut ends: Vec<(usize, usize, usize)> = Vec::new();
    let (mut early, mut late) = (0.0, 0.0);
    for (i, l) in lane.links.iter().enumerate() {
        let (a, b) = (spots[l.from], spots[l.to]);
        let (from, to) = (boxes[l.from], boxes[l.to]);
        if short(l) && a.rank == b.rank {
            // Between the main line and the unit beside it: next to each other when there are
            // two, the way out first.
            let out = a.side == 0;
            let mut pair: Vec<&Link> = lane
                .links
                .iter()
                .filter(|o| (o.from, o.to) == (l.from, l.to) || (o.to, o.from) == (l.from, l.to))
                .collect();
            pair.sort_by_key(|o| spots[o.from].side);
            let nth = pair.iter().position(|o| *o == l).unwrap_or(0);
            let u = a.rank as f32 * (s.node.0 + s.rank)
                + s.node.0 * (nth + 1) as f32 / (pair.len() + 1) as f32;
            let (v0, v1) = if out {
                (from.v1, to.v0 - 2.0)
            } else {
                (from.v0, to.v1 + 2.0)
            };
            let label = beside(u, f32::midpoint(v0, v1), out, s);
            let head = (0.0, if out { 1.0 } else { -1.0 });
            put(i, ((u, v0), vec![Seg::Line((u, v1))]), head, Some(label));
        } else if short(l) {
            // To the next unit: a line for each node, or one between two groups.
            let (ms, ns) = (&spans[l.from], &spans[l.to]);
            let next = |x: &Span, y: &Span| {
                let (p, q) = ((x.u1, x.mid()), (y.u0 - 2.0, y.mid()));
                let half = f32::midpoint(p.0, q.0);
                let seg = if (p.1 - q.1).abs() < 0.5 {
                    Seg::Line(q)
                } else {
                    Seg::Curve(q, (half, p.1), (half, q.1))
                };
                (p, vec![seg])
            };
            if ms.len() > 1 && ns.len() > 1 {
                put(i, next(&from, &to), (1.0, 0.0), None);
            } else {
                for (m, x) in ms {
                    for (n, y) in ns {
                        let w = put(i, next(x, y), (1.0, 0.0), None);
                        ends.push((w, *m, *n));
                    }
                }
            }
        } else if on_main(l) {
            // Back along the main line, or past units of it: in the margin before it.
            let v = before - clear - early * TRACK;
            early += 1.0;
            let (p, q) = (
                from.u0 + (from.u1 - from.u0) * 0.66,
                to.u0 + (to.u1 - to.u0) * 0.34,
            );
            let line = rounded(&[(p, from.v0), (p, v), (q, v), (q, to.v0 - 2.0)]);
            let label = over(f32::midpoint(p, q), v, s);
            put(i, line, (0.0, 1.0), Some(label));
        } else {
            // From or to a unit beside the main line: under everything, then up to the start
            // of the unit it goes to.
            let v = edge + clear + late * TRACK;
            late += 1.0;
            let p = f32::midpoint(from.u0, from.u1);
            let gap = (to.u0 - s.rank / 2.0 - 2.0).max(-PAD / 2.0);
            let into = to.v0 + (to.v1 - to.v0) * 0.8;
            let line = rounded(&[
                (p, from.v1),
                (p, v),
                (gap, v),
                (gap, into),
                (to.u0 - 2.0, into),
            ]);
            let label = over(f32::midpoint(p, gap), v, s);
            put(i, line, (1.0, 0.0), Some(label));
        }
    }
    for (w, m, n) in ends {
        (wires[w].from, wires[w].to) = (Some(m), Some(n));
    }
    let ranks = spots.iter().map(|p| p.rank + 1).max().unwrap_or(1) as f32;
    Placed {
        nodes,
        frames,
        wires,
        size: (ranks * s.node.0 + (ranks - 1.0) * s.rank, edge + after),
    }
}

/// A label beside a short wire at `u`, on the side away from the wire it is paired with.
fn beside(u: f32, mid: f32, out: bool, s: &Scale) -> Label {
    if s.down {
        let wide = LABEL + 2.0;
        return Label {
            rect: Rect {
                x: if out { u - 17.0 } else { u + 4.0 },
                y: mid - wide / 2.0,
                w: 14.0,
                h: wide,
            },
            side: Side::Middle,
        };
    }
    Label {
        rect: Rect {
            x: if out { u - LABEL - 7.0 } else { u + 8.0 },
            y: mid - 7.0,
            w: LABEL,
            h: 14.0,
        },
        side: if out { Side::Right } else { Side::Left },
    }
}

/// A label in the middle of a wire that runs along the flow at `v`.
fn over(u: f32, v: f32, s: &Scale) -> Label {
    let (along, across) = if s.down { (14.0, WIDE) } else { (WIDE, 14.0) };
    Label {
        rect: Rect {
            x: u - along / 2.0,
            y: v - across / 2.0,
            w: along,
            h: across,
        },
        side: Side::Over,
    }
}

/// Places `lanes` running `dir`.
#[must_use]
pub(crate) fn plan(lanes: &[Lane], dir: Direction) -> Plan {
    if lanes.is_empty() {
        return Plan::default();
    }
    let s = Scale::new(dir);
    let placed: Vec<Placed> = lanes.iter().map(|l| place(l, &s)).collect();
    let long = placed.iter().map(|p| p.size.0).fold(0.0, f32::max);
    let count = lanes
        .iter()
        .flat_map(|l| &l.units)
        .flat_map(|u| &u.nodes)
        .map(|n| n + 1)
        .max()
        .unwrap_or(0);
    let mut out = Plan {
        nodes: vec![Rect::default(); count],
        ..Plan::default()
    };
    let mut at = 0.0;
    for (i, p) in placed.into_iter().enumerate() {
        // The lane's panel, and where its own corner goes.
        let (panel, corner) = if s.down {
            let w = p.size.1.max(NODE.0) + 2.0 * PAD;
            let r = Rect {
                x: at,
                y: 0.0,
                w,
                h: long + PAD + HEAD,
            };
            at += w + LANE_GAP;
            (r, (r.x + PAD, HEAD))
        } else {
            let h = p.size.1 + PAD + HEAD;
            let r = Rect {
                x: 0.0,
                y: at,
                w: long + 2.0 * PAD,
                h,
            };
            at += h + LANE_GAP;
            (r, (PAD, r.y + HEAD))
        };
        let xy = |(u, v): At| {
            let (x, y) = if s.down { (v, u) } else { (u, v) };
            (corner.0 + x, corner.1 + y)
        };
        let rect = |r: Rect| {
            let (x, y) = xy((r.x, r.y));
            let (w, h) = if s.down { (r.h, r.w) } else { (r.w, r.h) };
            Rect { x, y, w, h }
        };
        let span = |b: Span| {
            rect(Rect {
                x: b.u0,
                y: b.v0,
                w: b.u1 - b.u0,
                h: b.v1 - b.v0,
            })
        };
        for (n, b) in p.nodes {
            out.nodes[n] = span(b);
        }
        out.frames.extend(p.frames.into_iter().map(span));
        out.wires.extend(p.wires.into_iter().map(|w| {
            let head = if s.down { (w.head.1, w.head.0) } else { w.head };
            Wire {
                lane: i,
                start: xy(w.start),
                segs: w
                    .segs
                    .into_iter()
                    .map(|g| match g {
                        Seg::Line(a) => Seg::Line(xy(a)),
                        Seg::Curve(a, b, c) => Seg::Curve(xy(a), xy(b), xy(c)),
                    })
                    .collect(),
                head,
                label: w.label.map(|l| Label {
                    rect: rect(l.rect),
                    side: l.side,
                }),
                ..w
            }
        }));
        out.lanes.push(panel);
    }
    let far = (at - LANE_GAP).max(0.0);
    out.size = if s.down {
        (far, long + PAD + HEAD)
    } else {
        (long + 2.0 * PAD, far)
    };
    out
}

/// The node to go to from `at` in a direction (one of the four axes), or none at the edge: the
/// nearest one that lies more that way than aside.
#[must_use]
pub(crate) fn toward(nodes: &[Rect], at: usize, dir: (f32, f32)) -> Option<usize> {
    let here = nodes.get(at)?;
    nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let (dx, dy) = (n.x - here.x, n.y - here.y);
            let along = dx * dir.0 + dy * dir.1;
            let aside = (dx * dir.1).abs() + (dy * dir.0).abs();
            (along > 4.0 && aside <= along * 1.15).then_some((i, along + aside * 2.0))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(n: &[usize]) -> Unit {
        Unit {
            nodes: n.to_vec(),
            group: n.len() > 1,
        }
    }

    fn link(from: usize, to: usize, pass: bool) -> Link {
        Link { from, to, pass }
    }

    /// Analyze, Build, Test, Fix (beside Test, both ways), Review.
    fn looping() -> Lane {
        Lane {
            units: (0..5).map(|n| unit(&[n])).collect(),
            links: vec![
                link(0, 1, true),
                link(1, 2, true),
                link(2, 4, true),
                link(3, 2, true),
                link(2, 3, false),
            ],
        }
    }

    /// Build, then two at the same time, then Approve; Approve sends back to Build.
    fn forked() -> Lane {
        Lane {
            units: vec![unit(&[5]), unit(&[6, 7]), unit(&[8])],
            links: vec![link(0, 1, true), link(1, 2, true), link(2, 0, false)],
        }
    }

    fn apart(a: &Rect, b: &Rect) -> bool {
        a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
    }

    fn inside(a: &Rect, b: &Rect) -> bool {
        a.x >= b.x && a.y >= b.y && a.x + a.w <= b.x + b.w && a.y + a.h <= b.y + b.h
    }

    #[test]
    fn the_main_line_runs_on_and_a_fix_sits_beside_its_test() {
        let p = plan(&[looping()], Direction::Across);
        let n = &p.nodes;
        assert!(
            [n[0].y, n[1].y, n[2].y, n[4].y]
                .iter()
                .all(|y| *y == n[0].y)
        );
        assert!(n[0].x < n[1].x && n[1].x < n[2].x && n[2].x < n[4].x);
        assert_eq!(n[3].x, n[2].x, "beside the test");
        assert!(n[3].y > n[2].y + n[2].h);
        // Down is the same with the axes swapped.
        let d = plan(&[looping()], Direction::Down);
        assert_eq!(d.nodes[3].y, d.nodes[2].y);
        assert!(d.nodes[3].x > d.nodes[2].x + NODE.0);
        assert!(d.nodes[1].y > d.nodes[0].y);
        // The way there and back run side by side, with words on their outer sides.
        let short: Vec<_> = p.wires.iter().filter(|w| w.label.is_some()).collect();
        assert_eq!(short.len(), 2);
        let (back, out) = (short[0], short[1]);
        assert!(out.start.0 < back.start.0);
        assert_eq!((out.head, back.head), ((0.0, 1.0), (0.0, -1.0)));
    }

    #[test]
    fn a_group_forks_joins_and_a_way_back_runs_in_the_margin() {
        for dir in [Direction::Across, Direction::Down] {
            let p = plan(&[looping(), forked()], dir);
            assert_eq!(p.frames.len(), 1);
            assert!(inside(&p.nodes[6], &p.frames[0]) && inside(&p.nodes[7], &p.frames[0]));
            let fork: Vec<_> = p
                .wires
                .iter()
                .filter(|w| w.lane == 1 && w.link == 0)
                .map(|w| (w.from, w.to))
                .collect();
            assert_eq!(fork, [(Some(5), Some(6)), (Some(5), Some(7))]);
            let back = p.wires.iter().find(|w| w.lane == 1 && w.link == 2);
            let words = back.and_then(|w| w.label).map(|l| l.rect);
            assert!(words.is_some_and(|r| {
                p.nodes.iter().chain(&p.frames).all(|n| apart(&r, n)) && inside(&r, &p.lanes[1])
            }));
        }
    }

    /// Nothing overlaps or leaves its lane, whatever the graph looks like.
    #[test]
    fn everything_fits_for_odd_graphs() {
        let odd = Lane {
            units: vec![
                unit(&[0]),
                unit(&[1, 2, 3]),
                unit(&[4]),
                unit(&[5]),
                unit(&[6]),
                unit(&[7]),
            ],
            links: vec![
                link(0, 1, true),
                link(1, 2, true),
                link(2, 2, false),
                link(1, 3, false),
                link(3, 0, true),
                link(2, 4, false),
                link(4, 1, false),
                link(0, 2, false),
            ],
        };
        for dir in [Direction::Across, Direction::Down] {
            let p = plan(std::slice::from_ref(&odd), dir);
            let lane = &p.lanes[0];
            for (i, a) in p.nodes.iter().enumerate() {
                assert!(inside(a, lane), "node {i} in {lane:?}: {a:?}");
                assert!(p.nodes[..i].iter().all(|b| apart(a, b)), "node {i} alone");
            }
            for w in &p.wires {
                for at in std::iter::once(w.start).chain(std::iter::once(w.end())) {
                    assert!(at.0 >= lane.x && at.0 <= lane.x + lane.w, "{w:?}");
                    assert!(at.1 >= lane.y && at.1 <= lane.y + lane.h, "{w:?}");
                }
                if let Some(l) = w.label {
                    assert!(
                        l.rect.y >= HEAD - 8.0 && l.rect.y + l.rect.h <= lane.h,
                        "{w:?}"
                    );
                }
            }
        }
        assert_eq!(plan(&[], Direction::Across).size, (0.0, 0.0));
        assert_eq!(plan(&[Lane::default()], Direction::Down).nodes.len(), 0);
    }

    #[test]
    fn keys_go_to_the_nearest_stage_that_way() {
        let p = plan(&[looping()], Direction::Across);
        let go = |at, dir| toward(&p.nodes, at, dir);
        assert_eq!(go(0, (1.0, 0.0)), Some(1));
        assert_eq!(go(2, (0.0, 1.0)), Some(3));
        assert_eq!(go(3, (0.0, -1.0)), Some(2));
        assert_eq!(go(4, (1.0, 0.0)), None);
    }
}
