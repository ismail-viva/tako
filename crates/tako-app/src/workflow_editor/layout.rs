//! Where the Workflows page draws one profile's graph: pure geometry.
//!
//! The nodes stand in a row in the order they are listed, each as wide as its name. A group is
//! a frame around its stages, in the order the group runs them. An edge to the next node is a
//! straight arrow. Everything that goes back runs under the row: the edges of one kind that
//! end at the same node share one line, so three checks that go back to Build read as one way
//! back. A stage that only runs when a check fails (Fix) stands under that check. The first
//! arrow in and the last one out aren't drawn: every graph has them.

use tako_core::workflow::handoff::START;
use tako_core::workflow::{Condition, END, Edge, EdgeKind, Graph};

use crate::flow::layout::{At, Rect, Seg, rounded};

/// How wide a semibold text is at a size.
pub(crate) type Ruler<'a> = &'a dyn Fn(&str, f32) -> f32;

/// Around everything, for the ring of what is selected.
const PAD: f32 = 4.0;
/// The middle of the row, under the room for a group's heading.
const MID: f32 = PAD + 37.0;
/// From the middle of the row down to a frame's lower edge, the row's floor.
const DROP: f32 = 25.0;
/// Padding beside a group's stages.
const BESIDE: f32 = 9.0;
/// A stage under its check: how far its middle is under the row's floor, and its height.
const SIDE: (f32, f32) = (22.0, 20.0);
/// Between the shared lines under the row.
const TRACK: f32 = 24.0;
/// The size of a stage's name, with and without its role under it.
pub(crate) const NAME: (f32, f32) = (12.5, 12.0);
/// The size of a role's name.
pub(crate) const ROLE: f32 = 10.5;
/// The size of what stands on a line.
const NOTE: f32 = 10.5;

/// How a line is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// To the next node.
    Next,
    /// To the next stage of the same group.
    Inner,
    /// Taken when a check fails.
    Back,
    /// Any other way: a jump, or a named result.
    Jump,
    /// Not drawn: the arrow in, the last one out, and an edge that names nothing on show.
    Hidden,
}

/// One drawn edge.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wire {
    /// How it is drawn.
    pub(crate) look: Look,
    /// Its start.
    pub(crate) start: At,
    /// Its steps.
    pub(crate) segs: Vec<Seg>,
    /// The way the arrow at its end points; none where it joins a line another edge drew.
    pub(crate) head: Option<At>,
    /// The way the arrow at its start points, for an edge both sides may use.
    pub(crate) tail: Option<At>,
    /// What takes the click.
    pub(crate) hit: Rect,
}

impl Wire {
    const fn hidden() -> Self {
        Self {
            look: Look::Hidden,
            start: (0.0, 0.0),
            segs: Vec::new(),
            head: None,
            tail: None,
            hit: Rect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
        }
    }

    /// Where it ends.
    pub(crate) fn end(&self) -> At {
        self.segs.last().map_or(self.start, |s| match s {
            Seg::Line(p) | Seg::Curve(p, _, _) => *p,
        })
    }
}

/// A short text on a line: how often it may be taken, or its result.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Note {
    /// The edge a click on it picks.
    pub(crate) edge: usize,
    /// Its box.
    pub(crate) rect: Rect,
    /// What it says.
    pub(crate) text: String,
}

/// A stage's box and its name in lines.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Spot {
    /// The stage.
    pub(crate) key: String,
    /// Its box.
    pub(crate) rect: Rect,
    /// Its name, in one line or two.
    pub(crate) lines: Vec<String>,
    /// It stands under the check it runs for.
    pub(crate) side: bool,
}

/// A graph with everything placed.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Plan {
    /// Its size.
    pub(crate) size: At,
    /// Every stage, in the graph's stage order.
    pub(crate) stages: Vec<Spot>,
    /// Every group's frame, by key.
    pub(crate) groups: Vec<(String, Rect)>,
    /// Every edge's line, by its place in the graph's edge list.
    pub(crate) wires: Vec<Wire>,
    /// What stands on the lines under the row.
    pub(crate) notes: Vec<Note>,
    /// The ends in the middle of the row: the edge that ends there and its mark.
    pub(crate) ends: Vec<(usize, Rect)>,
    /// Roles aren't written on the stages and long names take two lines.
    pub(crate) compact: bool,
}

impl Plan {
    /// The box of stage `key`.
    pub(crate) fn stage(&self, key: &str) -> Option<Rect> {
        self.stages.iter().find(|s| s.key == key).map(|s| s.rect)
    }

    /// The frame of group `key`.
    pub(crate) fn group(&self, key: &str) -> Option<Rect> {
        self.groups.iter().find(|(k, _)| k == key).map(|(_, r)| *r)
    }

    /// The box of node `key`: a stage or a group.
    fn node(&self, key: &str) -> Option<Rect> {
        self.group(key).or_else(|| self.stage(key))
    }
}

/// How often an edge may be taken, as its line says it.
pub(crate) fn times(e: &Edge) -> String {
    match (&e.on, e.max_tries) {
        (Condition::Result(name), None) => name.clone(),
        (Condition::Result(name), Some(n)) => format!("{name} {n}×"),
        (_, Some(n)) => format!("{n}×"),
        (_, None) => "no limit".to_owned(),
    }
}

/// The stages that only run when a check fails, each with the check it goes back to: it stands
/// alone, every edge into it is for a failure, and it passes to that check.
pub(crate) fn sides(g: &Graph) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for key in g.nodes() {
        if g.group(key).is_some() {
            continue;
        }
        let mut into = g.edges.iter().filter(|e| e.to == key).peekable();
        if into.peek().is_none() || into.any(|e| e.on != Condition::Fail) {
            continue;
        }
        let mut from = g.edges.iter().filter(|e| e.from == key);
        let (Some(back), None) = (from.next(), from.next()) else {
            continue;
        };
        let check = back.to.as_str();
        let free = !out.iter().any(|(k, c)| c == check || k == check);
        if back.on == Condition::Pass && check != END && check != key && free {
            out.push((key.to_owned(), check.to_owned()));
        }
    }
    out
}

/// Places `g`; `compact` leaves the roles out and wraps long names.
#[must_use]
#[allow(clippy::cast_precision_loss)] // A graph has a handful of nodes and lines.
#[allow(clippy::too_many_lines)] // The row, then the lines under it.
pub(crate) fn plan(g: &Graph, compact: bool, ruler: Ruler) -> Plan {
    let side = sides(g);
    let is_side = |key: &str| side.iter().any(|(k, _)| k == key);
    let nodes: Vec<&str> = g.nodes().into_iter().filter(|k| !is_side(k)).collect();
    let (gap, inner) = if compact { (24.0, 12.0) } else { (27.0, 16.0) };
    let mut out = Plan {
        compact,
        ..Plan::default()
    };
    // A stage's width and its name's lines.
    let measure = |key: &str, member: bool| -> (f32, Vec<String>) {
        let Some(s) = g.stage(key) else {
            return (52.0, vec![key.to_owned()]);
        };
        let extra = if s.open { 15.0 } else { 0.0 };
        if compact {
            let whole = ruler(&s.name, NAME.1);
            let lines = if whole > 62.0 {
                halves(&s.name, ruler)
            } else {
                vec![s.name.clone()]
            };
            let widest = lines.iter().map(|l| ruler(l, NAME.1)).fold(0.0, f32::max);
            return ((widest + 18.0 + extra).max(44.0).round(), lines);
        }
        let mut w = ruler(&s.name, NAME.0) + 22.0 + extra;
        if !member {
            let role = who(g, key, s.optional);
            w = w.max(ruler(&role, ROLE) + 34.0);
        }
        (w.max(52.0).round(), vec![s.name.clone()])
    };
    let mut spots: Vec<Spot> = Vec::new();
    let mut x = PAD;
    for (i, node) in nodes.iter().enumerate() {
        if i > 0 {
            x += gap;
        }
        if let Some(group) = g.group(node) {
            let left = x;
            x += BESIDE;
            let h = if compact { 34.0 } else { 30.0 };
            for (j, key) in group.stages.iter().enumerate() {
                if j > 0 {
                    x += inner;
                }
                let (w, lines) = measure(key, true);
                spots.push(Spot {
                    key: key.clone(),
                    rect: Rect {
                        x,
                        y: MID - h / 2.0,
                        w,
                        h,
                    },
                    lines,
                    side: false,
                });
                x += w;
            }
            x += BESIDE;
            let heading = ruler(&group_heading(&group.role, compact), ROLE) + 32.0;
            x = x.max((left + heading).round());
            out.groups.push((
                group.key.clone(),
                Rect {
                    x: left,
                    y: MID - 37.0,
                    w: x - left,
                    h: 37.0 + DROP,
                },
            ));
        } else {
            let (w, lines) = measure(node, false);
            let h = if compact { 38.0 } else { 42.0 };
            spots.push(Spot {
                key: (*node).to_owned(),
                rect: Rect {
                    x,
                    y: MID - h / 2.0,
                    w,
                    h,
                },
                lines,
                side: false,
            });
            x += w;
        }
    }
    let mut right = x;
    let floor = MID + DROP;
    let row = |spots: &[Spot], out: &Plan, key: &str| -> Option<Rect> {
        out.group(key)
            .or_else(|| spots.iter().find(|s| s.key == key).map(|s| s.rect))
    };
    for (key, check) in &side {
        let Some(at) = row(&spots, &out, check) else {
            continue;
        };
        let name = g.stage(key).map_or(key.clone(), |s| s.name.clone());
        let w = (ruler(&name, 11.0) + 30.0).max(44.0).round();
        let rect = Rect {
            x: (at.x + at.w / 2.0 - w / 2.0).max(PAD),
            y: floor + SIDE.0 - SIDE.1 / 2.0,
            w,
            h: SIDE.1,
        };
        right = right.max(rect.x + rect.w);
        spots.push(Spot {
            key: key.clone(),
            rect,
            lines: vec![name],
            side: true,
        });
    }
    // In the graph's own stage order, so a stage's number is its place in both lists.
    out.stages = g
        .stages
        .iter()
        .filter_map(|s| spots.iter().find(|p| p.key == s.key).cloned())
        .collect();

    let place = |key: &str| nodes.iter().position(|n| *n == key);
    let mut low = floor;
    if !side.is_empty() {
        low = floor + SIDE.0 + SIDE.1 / 2.0;
    }
    // The first line under the row; the later ones follow.
    let mut next_track = if side.is_empty() {
        floor + 15.0
    } else {
        floor + SIDE.0 + SIDE.1 / 2.0 + 14.0
    };
    let mut straight: Vec<(usize, usize)> = Vec::new();
    // The lines under the row so far: where they end, their look, their height, their edges.
    let mut tracks: Vec<(String, Look, f32, Vec<usize>)> = Vec::new();
    // How many lines leave or reach a node's lower edge, to keep them apart.
    let mut below: Vec<(String, i32)> = Vec::new();
    let mut slot = |key: &str| -> f32 {
        let at = below.iter().position(|(k, _)| k == key);
        let at = at.unwrap_or_else(|| {
            below.push((key.to_owned(), 0));
            below.len() - 1
        });
        below[at].1 += 1;
        let n = below[at].1;
        // In the middle, then to its right and left by turns.
        let step = (n / 2) as f32 * 14.0;
        if n % 2 == 0 { step } else { -step }
    };
    for (i, e) in g.edges.iter().enumerate() {
        let both = e.kind == EdgeKind::Collaborate;
        if e.from == START {
            out.wires.push(Wire::hidden());
            continue;
        }
        if e.kind == EdgeKind::Continue {
            let ends = (out.stage(&e.from), out.stage(&e.to));
            out.wires.push(match ends {
                (Some(a), Some(b)) if b.x > a.x => {
                    let (start, end) = ((a.x + a.w, MID), (b.x, MID));
                    Wire {
                        look: Look::Inner,
                        start,
                        segs: vec![Seg::Line(end)],
                        head: Some((1.0, 0.0)),
                        tail: None,
                        hit: Rect {
                            x: start.0,
                            y: MID - 10.0,
                            w: end.0 - start.0,
                            h: 20.0,
                        },
                    }
                }
                _ => Wire::hidden(),
            });
            continue;
        }
        let Some(a) = out.node(&e.from) else {
            out.wires.push(Wire::hidden());
            continue;
        };
        if e.to == END {
            let last = nodes.last() == Some(&e.from.as_str()) && e.on == Condition::Pass;
            if last {
                out.wires.push(Wire::hidden());
                continue;
            }
            let x = a.x + a.w / 2.0 + slot(&e.from);
            let mark = Rect {
                x: x - 17.0,
                y: floor + 12.0,
                w: 34.0,
                h: 18.0,
            };
            low = low.max(mark.y + mark.h);
            next_track = next_track.max(low + 12.0);
            out.ends.push((i, mark));
            out.wires.push(Wire {
                look: if e.on == Condition::Fail {
                    Look::Back
                } else {
                    Look::Jump
                },
                start: (x, a.y + a.h + 2.0),
                segs: vec![Seg::Line((x, mark.y))],
                head: Some((0.0, 1.0)),
                tail: None,
                hit: mark,
            });
            continue;
        }
        let Some(b) = out.node(&e.to) else {
            out.wires.push(Wire::hidden());
            continue;
        };
        // Between a check and the stage under it: down on the left, back up on the right.
        let down = side.iter().any(|(k, c)| *k == e.to && *c == e.from);
        let up = side.iter().any(|(k, c)| *k == e.from && *c == e.to);
        if down || up {
            let check = if down { a } else { b };
            let under = if down { b } else { a };
            let x = check.x + check.w / 2.0 + if down { -7.0 } else { 7.0 };
            let (top, foot) = ((x, check.y + check.h + 2.0), (x, under.y - 1.0));
            let (start, end, head) = if down {
                (top, foot, (0.0, 1.0))
            } else {
                (foot, top, (0.0, -1.0))
            };
            out.wires.push(Wire {
                look: Look::Back,
                start,
                segs: vec![Seg::Line(end)],
                head: Some(head),
                tail: None,
                hit: Rect {
                    x: x - 6.0,
                    y: top.1,
                    w: 12.0,
                    h: foot.1 - top.1,
                },
            });
            continue;
        }
        // Another check, to the stage under the first: along its height into its side.
        if side.iter().any(|(k, _)| *k == e.to) {
            let y = b.y + b.h / 2.0;
            let x = a.x + a.w / 2.0;
            let right_side = x > b.x + b.w;
            let end = if right_side {
                (b.x + b.w + 2.0, y)
            } else {
                (b.x - 2.0, y)
            };
            let start = (x, a.y + a.h + 2.0);
            let (first, segs) = rounded(&[start, (x, y), end]);
            out.wires.push(Wire {
                look: Look::Back,
                start: first,
                segs,
                head: Some((if right_side { -1.0 } else { 1.0 }, 0.0)),
                tail: None,
                hit: Rect {
                    x: x - 7.0,
                    y: start.1,
                    w: 14.0,
                    h: y - start.1 + 4.0,
                },
            });
            continue;
        }
        if let Some((from, to)) = place(&e.from).zip(place(&e.to))
            && to == from + 1
            && e.on == Condition::Pass
            && !straight.contains(&(from, to))
        {
            straight.push((from, to));
            let (start, end) = ((a.x + a.w + 4.0, MID), (b.x - 4.0, MID));
            out.wires.push(Wire {
                look: Look::Next,
                start,
                segs: vec![Seg::Line(end)],
                head: Some((1.0, 0.0)),
                tail: both.then_some((-1.0, 0.0)),
                hit: Rect {
                    x: a.x + a.w,
                    y: MID - 11.0,
                    w: b.x - a.x - a.w,
                    h: 22.0,
                },
            });
            continue;
        }
        let look = if e.on == Condition::Fail {
            Look::Back
        } else {
            Look::Jump
        };
        // One line for the failures that end at the same node; any other way has its own.
        let shared = tracks
            .iter()
            .position(|(to, l, _, _)| look == Look::Back && *to == e.to && *l == look);
        let at = shared.unwrap_or_else(|| {
            tracks.push((e.to.clone(), look, next_track, Vec::new()));
            low = low.max(next_track + 10.0);
            next_track += TRACK;
            tracks.len() - 1
        });
        let y = tracks[at].2;
        let x = a.x + a.w / 2.0 + slot(&e.from);
        let end_x = match tracks[at].3.first() {
            Some(first) => out.wires[*first].end().0,
            None => b.x + b.w / 2.0 + slot(&e.to),
        };
        // A line that joins another stops where that one comes down, so no part is drawn twice.
        let joins = tracks[at]
            .3
            .iter()
            .map(|i| out.wires[*i].start.0)
            .filter(|j| (*j - end_x) * (x - *j) > 0.0)
            .min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()));
        tracks[at].3.push(i);
        let start = (x, a.y + a.h + 2.0);
        let end = (end_x, b.y + b.h + 2.0);
        let (first, segs) = match joins {
            Some(j) => rounded(&[start, (x, y), (j, y)]),
            None => rounded(&[start, (x, y), (end_x, y), end]),
        };
        out.wires.push(Wire {
            look,
            start: first,
            segs,
            head: shared.is_none().then_some((0.0, -1.0)),
            tail: None,
            hit: Rect {
                x: x - 7.0,
                y: start.1,
                w: 14.0,
                h: y - start.1 + 4.0,
            },
        });
    }
    // What each line under the row says: once when its edges agree, else at each corner.
    for (_, _, y, edges) in &tracks {
        let said: Vec<String> = edges.iter().map(|i| times(&g.edges[*i])).collect();
        let same = said.windows(2).all(|p| p[0] == p[1]);
        let end = out.wires[edges[0]].end().0;
        let put: Vec<(usize, f32, String)> = if same {
            // Between the end and the nearest edge into the line.
            let near = edges
                .iter()
                .map(|i| out.wires[*i].start.0)
                .min_by(|a, b| (a - end).abs().total_cmp(&(b - end).abs()))
                .unwrap_or(end);
            vec![(edges[0], end.midpoint(near), said[0].clone())]
        } else {
            edges
                .iter()
                .zip(said)
                .map(|(i, text)| (*i, out.wires[*i].start.0, text))
                .collect()
        };
        for (edge, x, text) in put {
            let w = (ruler(&text, NOTE) + 14.0).max(26.0).round();
            let rect = Rect {
                x: x - w / 2.0,
                y: y - 9.0,
                w,
                h: 18.0,
            };
            right = right.max(rect.x + rect.w);
            out.notes.push(Note { edge, rect, text });
        }
    }
    out.size = (right + PAD, low + PAD);
    out
}

/// A group's heading: its role, and that it is one session where there is room to say so.
pub(crate) fn group_heading(role: &str, compact: bool) -> String {
    let role = crate::components::badge::status_label(role);
    if compact {
        role
    } else {
        format!("{role}, one session")
    }
}

/// Who runs the stage `key`, as the line under its name: its role or you, and whether it can
/// be skipped.
pub(crate) fn who(g: &Graph, key: &str, optional: bool) -> String {
    let mut out = g
        .stage(key)
        .and_then(|s| s.role.as_deref())
        .map_or_else(|| "You".to_owned(), crate::components::badge::status_label);
    if optional {
        out.push_str(" · can skip");
    }
    out
}

/// A name in two lines, broken where they come out most even; one word stays whole.
fn halves(name: &str, ruler: Ruler) -> Vec<String> {
    name.char_indices()
        .filter(|(_, c)| *c == ' ')
        .map(|(i, _)| (name[..i].to_owned(), name[i + 1..].to_owned()))
        .min_by(|a, b| {
            let widest = |(x, y): &(String, String)| ruler(x, NAME.1).max(ruler(y, NAME.1));
            widest(a).total_cmp(&widest(b))
        })
        .map_or_else(|| vec![name.to_owned()], |(a, b)| vec![a, b])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_core::workflow::{Group, Profile, Stage, StageType, templates};

    use super::*;

    /// About as wide as Inter.
    fn ruler(text: &str, size: f32) -> f32 {
        text.chars().count() as f32 * size * 0.58
    }

    fn placed(g: &Graph) -> Plan {
        plan(g, false, &ruler)
    }

    fn staged(key: &str) -> Stage {
        let mut s = Stage::new(key, key, StageType::Build);
        s.role = Some("developer".into());
        s
    }

    fn row() -> Graph {
        Graph::sequential(vec![staged("a"), staged("b"), staged("c")])
    }

    fn fail(from: &str, to: &str, tries: u32) -> Edge {
        Edge {
            on: Condition::Fail,
            max_tries: Some(tries),
            ..Edge::new(from, to)
        }
    }

    fn apart(a: &Rect, b: &Rect) -> bool {
        a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
    }

    #[test]
    fn stages_stand_in_a_row_with_an_arrow_between_neighbours() {
        let g = row();
        let p = placed(&g);
        assert_eq!(p.wires.len(), g.edges.len());
        let keys: Vec<&str> = p.stages.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c"]);
        for pair in p.stages.windows(2) {
            assert!(apart(&pair[0].rect, &pair[1].rect));
            assert!((pair[0].rect.y - pair[1].rect.y).abs() < f32::EPSILON);
        }
        let looks: Vec<Look> = p.wires.iter().map(|w| w.look).collect();
        assert_eq!(looks, [Look::Hidden, Look::Next, Look::Next, Look::Hidden]);
        assert!(p.notes.is_empty() && p.ends.is_empty());
        let last = p.stages[2].rect;
        assert!(p.size.0 >= last.x + last.w && p.size.1 >= last.y + last.h);
    }

    /// Two failures that end at one stage share a line, said once; a named result has its own.
    #[test]
    fn ways_back_to_one_stage_share_a_line() {
        let mut g = row();
        g.edges.push(fail("b", "a", 2));
        g.edges.push(fail("c", "a", 2));
        g.edges.push(Edge {
            on: Condition::Result("skip".into()),
            ..Edge::new("a", "c")
        });
        let p = placed(&g);
        let (one, two, jump) = (&p.wires[4], &p.wires[5], &p.wires[6]);
        assert_eq!(
            (one.look, two.look, jump.look),
            (Look::Back, Look::Back, Look::Jump)
        );
        assert!(
            (one.start.0 - two.end().0).abs() < 8.0 && two.end().1 > one.end().1,
            "the second joins the first where that one comes down"
        );
        assert!(
            one.head.is_some() && two.head.is_none(),
            "one arrow is enough"
        );
        let said: Vec<&str> = p.notes.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(said, ["2×", "skip"]);
        assert!(p.notes[1].rect.y > p.notes[0].rect.y);
        assert!(!apart(&one.hit, &Rect { h: 40.0, ..one.hit }) && apart(&one.hit, &two.hit));
        assert!(p.size.1 > p.notes[1].rect.y + p.notes[1].rect.h);

        // With other limits each says its own.
        g.edges[5].max_tries = Some(3);
        let said: Vec<String> = placed(&g).notes.into_iter().map(|n| n.text).collect();
        assert_eq!(said, ["2×", "3×", "skip"]);
    }

    /// A stage only failures lead to stands under the check it goes back to.
    #[test]
    fn a_fix_stands_under_its_check() {
        let mut g = row();
        g.stages.insert(2, staged("fix"));
        g.edges.push(fail("b", "fix", 1));
        g.edges.push(fail("c", "fix", 1));
        g.edges.push(Edge::new("fix", "b"));
        assert_eq!(sides(&g), [("fix".to_owned(), "b".to_owned())]);
        let p = placed(&g);
        let (b, c, fix) = (
            p.stage("b").unwrap(),
            p.stage("c").unwrap(),
            p.stage("fix").unwrap(),
        );
        assert!(fix.y > b.y + b.h && !apart(&Rect { y: b.y, ..fix }, &b));
        assert!(c.x > b.x);
        // b to c is the row's own arrow: fix isn't in it.
        assert_eq!(p.wires[2].look, Look::Next);
        assert_eq!(p.wires[4].head, Some((0.0, 1.0)));
        assert_eq!(p.wires[5].head, Some((-1.0, 0.0)));
        assert_eq!(p.wires[6].head, Some((0.0, -1.0)));
        assert!(apart(&p.wires[4].hit, &p.wires[6].hit));

        // Once something passes to it, it is a stage of the row like any other.
        g.edges.push(Edge {
            on: Condition::Result("x".into()),
            ..Edge::new("a", "fix")
        });
        assert!(sides(&g).is_empty());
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
        let p = placed(&g);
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
        assert_eq!(p.wires[1].look, Look::Inner);
        assert_eq!(p.wires[2].tail, Some((-1.0, 0.0)), "both sides may ask");
        assert!(p.wires[2].start.0 > frame.x + frame.w);
        let keys: Vec<&str> = p.stages.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(
            keys,
            ["a", "b", "c"],
            "the stage list keeps the graph's order"
        );
    }

    /// An end before the last stage is marked, a loop on one stage leaves and comes back, and
    /// a second way between neighbours goes under.
    #[test]
    fn odd_ways_are_drawn_too() {
        let mut g = row();
        g.edges.push(Edge {
            on: Condition::Result("done".into()),
            ..Edge::new("a", END)
        });
        g.edges.push(fail("a", "b", 1));
        g.edges.push(fail("b", "b", 2));
        let p = placed(&g);
        assert_eq!(p.ends.len(), 1);
        assert_eq!(p.ends[0].0, 4);
        assert_eq!(p.wires[1].look, Look::Next);
        assert_eq!(p.wires[5].look, Look::Back);
        let own = &p.wires[6];
        assert!((own.start.0 - own.end().0).abs() > 1.0);
        for n in &p.notes {
            assert!(apart(&n.rect, &p.ends[0].1), "{n:?}");
        }
    }

    /// The names wrap and the roles go when the row would be too wide; every built-in graph
    /// then fits half a screen, and nothing in it overlaps.
    #[test]
    fn the_built_in_graphs_fit_half_a_screen_when_compact() {
        for t in templates::ALL {
            for profile in [Profile::Economy, Profile::Balanced, Profile::Performance] {
                let doc = t.doc();
                let g = doc.graph_for(profile);
                let full = placed(g);
                let small = plan(g, true, &ruler);
                let id = format!("{} {profile:?}", t.code);
                assert!(small.size.0 <= full.size.0, "{id}");
                assert!(small.size.0 < 660.0, "{id}: {}", small.size.0);
                assert_eq!(small.stages.len(), g.stages.len(), "{id}");
                for p in [&full, &small] {
                    for (i, a) in p.stages.iter().enumerate() {
                        for b in &p.stages[i + 1..] {
                            assert!(apart(&a.rect, &b.rect), "{id}: {} {}", a.key, b.key);
                        }
                    }
                    // One line back at most: the built-in ones agree on where to and how often.
                    assert!(p.notes.len() <= 1, "{id}: {:?}", p.notes);
                }
            }
        }
    }
}
