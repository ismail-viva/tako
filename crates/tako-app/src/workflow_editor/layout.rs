//! Where the editor draws one graph: pure geometry.
//!
//! The nodes stand in a row in the order they are listed, between a start dot and an end
//! pill. A group is a frame around its stages, which stand in the order the group runs them.
//! An edge to the very next node is a straight line; every other edge (a way back, a jump
//! ahead, a second edge between the same two) runs under the row on a track of its own. Each
//! edge has a badge on it, which shows its kind and takes the click.

use tako_core::workflow::handoff::START;
use tako_core::workflow::{END, EdgeKind, Graph};

use crate::flow::layout::{At, Rect, Seg, rounded};

/// A stage that stands alone.
const STAGE: (f32, f32) = (124.0, 56.0);
/// A stage inside a group.
const MEMBER: (f32, f32) = (104.0, 50.0);
/// Between two nodes: room for a badge and an arrow.
const GAP: f32 = 56.0;
/// Between two stages of a group.
const INNER: f32 = 40.0;
/// A group's frame: its padding and the heading over its stages.
const FRAME: (f32, f32) = (16.0, 34.0);
/// The start dot and the end pill.
const START_SIZE: f32 = 14.0;
const END_SIZE: (f32, f32) = (46.0, 26.0);
/// Around everything.
const PAD: f32 = 24.0;
/// Between the tracks under the row.
const TRACK: f32 = 30.0;
/// A badge's size; a Continue edge's is smaller.
pub(crate) const BADGE: f32 = 22.0;
pub(crate) const SMALL_BADGE: f32 = 18.0;

/// One drawn edge.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wire {
    /// Its start.
    pub(crate) start: At,
    /// Its steps.
    pub(crate) segs: Vec<Seg>,
    /// The way the arrow at its end points.
    pub(crate) head: At,
    /// The way the arrow at its start points, for an edge both sides may use.
    pub(crate) tail: Option<At>,
    /// The middle of its badge.
    pub(crate) badge: At,
    /// Whether it runs under the row.
    pub(crate) under: bool,
}

impl Wire {
    /// Where it ends.
    pub(crate) fn end(&self) -> At {
        self.segs.last().map_or(self.start, |s| match s {
            Seg::Line(p) | Seg::Curve(p, _, _) => *p,
        })
    }

    /// Its badge's box.
    pub(crate) fn badge_rect(&self, size: f32) -> Rect {
        Rect {
            x: self.badge.0 - size / 2.0,
            y: self.badge.1 - size / 2.0,
            w: size,
            h: size,
        }
    }
}

/// A graph with everything placed.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Plan {
    /// Its size.
    pub(crate) size: At,
    /// The start dot.
    pub(crate) start: Rect,
    /// The end pill.
    pub(crate) end: Rect,
    /// Every stage's box, by key, in the graph's stage order.
    pub(crate) stages: Vec<(String, Rect)>,
    /// Every group's frame, by key.
    pub(crate) groups: Vec<(String, Rect)>,
    /// Every edge's line, by its place in the graph's edge list.
    pub(crate) wires: Vec<Wire>,
}

impl Plan {
    /// The box of stage `key`.
    pub(crate) fn stage(&self, key: &str) -> Option<Rect> {
        self.stages.iter().find(|(k, _)| k == key).map(|(_, r)| *r)
    }

    /// The frame of group `key`.
    pub(crate) fn group(&self, key: &str) -> Option<Rect> {
        self.groups.iter().find(|(k, _)| k == key).map(|(_, r)| *r)
    }

    /// The box of node `key`: a stage, a group, the start or the end.
    fn node(&self, key: &str) -> Option<Rect> {
        match key {
            START => Some(self.start),
            END => Some(self.end),
            _ => self.group(key).or_else(|| self.stage(key)),
        }
    }
}

/// Places `g`.
#[must_use]
#[allow(clippy::cast_precision_loss)] // A graph has a handful of nodes and tracks.
pub(crate) fn plan(g: &Graph) -> Plan {
    let nodes: Vec<&str> = g.nodes();
    let tall = if g.groups.is_empty() {
        STAGE.1
    } else {
        MEMBER.1 + FRAME.0 + FRAME.1
    };
    let mid = PAD + tall / 2.0;
    let mut out = Plan::default();
    let mut x = PAD;
    out.start = Rect {
        x,
        y: mid - START_SIZE / 2.0,
        w: START_SIZE,
        h: START_SIZE,
    };
    x += START_SIZE + GAP;
    let mut stages: Vec<(String, Rect)> = Vec::new();
    for node in &nodes {
        if let Some(group) = g.group(node) {
            let n = group.stages.len().max(1) as f32;
            let w = FRAME.0 * 2.0 + n * MEMBER.0 + (n - 1.0) * INNER;
            let frame = Rect {
                x,
                y: mid - tall / 2.0,
                w,
                h: tall,
            };
            let mut at = x + FRAME.0;
            for key in &group.stages {
                stages.push((
                    key.clone(),
                    Rect {
                        x: at,
                        y: frame.y + FRAME.1,
                        w: MEMBER.0,
                        h: MEMBER.1,
                    },
                ));
                at += MEMBER.0 + INNER;
            }
            out.groups.push((group.key.clone(), frame));
            x += w + GAP;
        } else {
            stages.push((
                (*node).to_owned(),
                Rect {
                    x,
                    y: mid - STAGE.1 / 2.0,
                    w: STAGE.0,
                    h: STAGE.1,
                },
            ));
            x += STAGE.0 + GAP;
        }
    }
    // In the graph's own stage order, so a stage's number is its place in both lists.
    out.stages = g
        .stages
        .iter()
        .filter_map(|s| stages.iter().find(|(k, _)| *k == s.key).cloned())
        .collect();
    out.end = Rect {
        x,
        y: mid - END_SIZE.1 / 2.0,
        w: END_SIZE.0,
        h: END_SIZE.1,
    };
    let right = x + END_SIZE.0 + PAD;

    // The row's order, with the start before it and the end after.
    let place = |key: &str| match key {
        START => Some(0),
        END => Some(nodes.len() + 1),
        _ => nodes.iter().position(|n| *n == key).map(|i| i + 1),
    };
    let floor = PAD + tall;
    let mut tracks = 0_usize;
    let mut straight: Vec<(usize, usize)> = Vec::new();
    // How many lines already leave or reach a node's lower edge, to keep them apart.
    let mut below: Vec<(String, usize)> = Vec::new();
    let mut slot = |key: &str| {
        let i = match below.iter().position(|(k, _)| k == key) {
            Some(i) => i,
            None => {
                below.push((key.to_owned(), 0));
                below.len() - 1
            }
        };
        below[i].1 += 1;
        below[i].1 - 1
    };
    for e in &g.edges {
        let both = e.kind == EdgeKind::Collaborate;
        if e.kind == EdgeKind::Continue
            && let (Some(a), Some(b)) = (out.stage(&e.from), out.stage(&e.to))
            && b.x > a.x
        {
            let (start, end) = ((a.x + a.w, a.y + a.h / 2.0), (b.x, b.y + b.h / 2.0));
            out.wires.push(Wire {
                start,
                segs: vec![Seg::Line(end)],
                head: (1.0, 0.0),
                tail: None,
                badge: (start.0.midpoint(end.0), start.1),
                under: false,
            });
            continue;
        }
        let (Some(a), Some(b)) = (out.node(&e.from), out.node(&e.to)) else {
            // An edge that names nothing on show: a point, so the lists stay in step.
            out.wires.push(Wire {
                start: (0.0, 0.0),
                segs: Vec::new(),
                head: (1.0, 0.0),
                tail: None,
                badge: (0.0, 0.0),
                under: false,
            });
            continue;
        };
        let pair = place(&e.from).zip(place(&e.to));
        if let Some((from, to)) = pair
            && to == from + 1
            && !straight.contains(&(from, to))
        {
            straight.push((from, to));
            let (start, end) = ((a.x + a.w, mid), (b.x, mid));
            out.wires.push(Wire {
                start,
                segs: vec![Seg::Line(end)],
                head: (1.0, 0.0),
                tail: both.then_some((-1.0, 0.0)),
                badge: (start.0.midpoint(end.0), mid),
                under: false,
            });
            continue;
        }
        let y = floor + TRACK * (tracks as f32 + 1.0);
        tracks += 1;
        let nudge = |n: usize| (n as f32) * 14.0;
        let (start, end) = if e.from == e.to {
            (
                (a.x + a.w * 0.7 + nudge(slot(&e.from)), a.y + a.h),
                (a.x + a.w * 0.3 - nudge(slot(&e.to)), a.y + a.h),
            )
        } else {
            (
                (a.x + a.w * 0.62 + nudge(slot(&e.from)), a.y + a.h),
                (b.x + b.w * 0.38 - nudge(slot(&e.to)), b.y + b.h),
            )
        };
        let (first, segs) = rounded(&[start, (start.0, y), (end.0, y), end]);
        out.wires.push(Wire {
            start: first,
            segs,
            head: (0.0, -1.0),
            tail: both.then_some((0.0, -1.0)),
            badge: (start.0.midpoint(end.0), y),
            under: true,
        });
    }
    out.size = (right, floor + TRACK * (tracks as f32) + PAD + BADGE / 2.0);
    out
}

#[cfg(test)]
mod tests {
    use tako_core::workflow::{Condition, Edge, Group, Stage, StageType};

    use super::*;

    fn staged(key: &str) -> Stage {
        let mut s = Stage::new(key, key, StageType::Build);
        s.role = Some("developer".into());
        s
    }

    fn row() -> Graph {
        Graph::sequential(vec![staged("a"), staged("b"), staged("c")])
    }

    fn apart(a: &Rect, b: &Rect) -> bool {
        a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
    }

    #[test]
    fn stages_stand_in_a_row_with_a_straight_edge_between_neighbours() {
        let g = row();
        let p = plan(&g);
        assert_eq!(p.wires.len(), g.edges.len());
        let keys: Vec<&str> = p.stages.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c"]);
        for pair in p.stages.windows(2) {
            assert!(pair[0].1.x + pair[0].1.w < pair[1].1.x);
            assert!((pair[0].1.y - pair[1].1.y).abs() < f32::EPSILON);
        }
        assert!(p.start.x + p.start.w < p.stages[0].1.x);
        assert!(p.stages[2].1.x + p.stages[2].1.w < p.end.x);
        for w in &p.wires {
            assert!(!w.under && w.segs.len() == 1, "{w:?}");
            assert!(w.start.0 < w.badge.0 && w.badge.0 < w.end().0);
        }
        assert!(p.size.0 >= p.end.x + p.end.w && p.size.1 >= p.end.y + p.end.h);
    }

    #[test]
    fn a_way_back_and_a_jump_run_under_the_row_on_their_own_tracks() {
        let mut g = row();
        g.edges.push(Edge {
            on: Condition::Fail,
            max_tries: Some(2),
            ..Edge::new("c", "a")
        });
        g.edges.push(Edge {
            on: Condition::Result("skip".into()),
            ..Edge::new("a", "c")
        });
        let p = plan(&g);
        let (back, jump) = (&p.wires[4], &p.wires[5]);
        assert!(back.under && jump.under);
        let floor = p.stages.iter().map(|(_, r)| r.y + r.h).fold(0.0, f32::max);
        assert!(back.badge.1 > floor && jump.badge.1 > back.badge.1);
        assert!(p.size.1 > jump.badge.1 + BADGE / 2.0);
        // Both end on the lower edge of the stage they reach, pointing up into it.
        let a = p.stage("a").unwrap();
        assert!((back.end().1 - (a.y + a.h)).abs() < 0.01);
        assert!(back.end().0 > a.x && back.end().0 < a.x + a.w);
        assert_eq!(back.head, (0.0, -1.0));
        // The two lines that meet the same stage keep apart.
        let c = p.stage("c").unwrap();
        assert!((jump.end().0 - back.start.0).abs() > 1.0);
        assert!(jump.end().0 > c.x && jump.end().0 < c.x + c.w);
    }

    #[test]
    fn a_group_frames_its_stages_in_the_order_it_runs_them() {
        let mut g = row();
        for s in &mut g.stages[..2] {
            s.role = None;
        }
        g.groups.push(Group {
            key: "g".into(),
            name: "Group".into(),
            role: "developer".into(),
            stages: vec!["b".into(), "a".into()],
        });
        g.edges = vec![
            Edge::new(START, "g"),
            Edge {
                kind: EdgeKind::Continue,
                ..Edge::new("b", "a")
            },
            Edge {
                kind: EdgeKind::Collaborate,
                ..Edge::new("g", "c")
            },
            Edge::new("c", END),
        ];
        let p = plan(&g);
        let frame = p.group("g").unwrap();
        let (a, b, c) = (
            p.stage("a").unwrap(),
            p.stage("b").unwrap(),
            p.stage("c").unwrap(),
        );
        assert!(b.x < a.x, "the group's order, not the list's");
        for r in [a, b] {
            assert!(r.x > frame.x && r.x + r.w < frame.x + frame.w);
            assert!(r.y > frame.y && r.y + r.h < frame.y + frame.h);
        }
        assert!(apart(&frame, &c) && apart(&a, &b));
        // The Continue edge joins the two stages inside; the others start at the frame.
        let cont = &p.wires[1];
        assert!((cont.start.0 - (b.x + b.w)).abs() < 0.01 && (cont.end().0 - a.x).abs() < 0.01);
        let out = &p.wires[2];
        assert!((out.start.0 - (frame.x + frame.w)).abs() < 0.01);
        assert_eq!(out.tail, Some((-1.0, 0.0)), "both sides may ask");
        // The stage list keeps the graph's order.
        let keys: Vec<&str> = p.stages.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c"]);
    }

    #[test]
    fn a_second_edge_between_neighbours_and_a_loop_on_one_stage_go_under() {
        let mut g = row();
        g.edges.push(Edge {
            on: Condition::Fail,
            ..Edge::new("a", "b")
        });
        g.edges.push(Edge {
            on: Condition::Fail,
            max_tries: Some(2),
            ..Edge::new("b", "b")
        });
        let p = plan(&g);
        assert!(!p.wires[1].under && p.wires[4].under && p.wires[5].under);
        let b = p.stage("b").unwrap();
        let own = &p.wires[5];
        assert!(
            own.start.0 > own.end().0,
            "out on the right, back in on the left"
        );
        assert!(own.end().0 > b.x && own.start.0 < b.x + b.w);
    }
}
