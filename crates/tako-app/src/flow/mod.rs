//! A workflow as a graph: what its stages and paths say ([`Graph`]), where they go
//! ([`layout`]) and how they are drawn ([`view`]). It knows nothing about tasks, so a run, a
//! delivery and a dashboard can show one.

pub(crate) mod layout;
pub(crate) mod view;

/// A stage in the graph.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Node {
    /// Its name.
    pub(crate) name: String,
    /// Its newest attempt's status, or `not_started`.
    pub(crate) status: String,
    /// The line under its name: who, how long, how often.
    pub(crate) sub: String,
    /// Whose face it shows.
    pub(crate) face: Option<String>,
}

/// What a lane's heading says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Head {
    /// A workspace's short code, as a chip.
    pub(crate) code: Option<String>,
    /// Its name.
    pub(crate) name: String,
    /// What it runs (`TDD v3`).
    pub(crate) note: String,
    /// Its status.
    pub(crate) status: String,
}

/// What a path between two units is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Path {
    /// When it is taken: `pass`, `fail` or a named result.
    pub(crate) on: String,
    /// It goes back to its own unit or an earlier one.
    pub(crate) back: bool,
    /// How often it was taken.
    pub(crate) taken: u32,
    /// How often it may be taken.
    pub(crate) max: Option<u32>,
    /// What it allows.
    pub(crate) kind: Kind,
}

/// What a path allows between its two ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The work goes on to the next stage's agent.
    #[default]
    HandOff,
    /// As a hand-off, and the two may message each other.
    Collaborate,
    /// The next stage of a group: the same agent goes on in the same session.
    Continue,
}

impl Kind {
    /// The kind takod names.
    pub(crate) fn of(name: &str) -> Self {
        match name {
            "collaborate" => Self::Collaborate,
            "continue" => Self::Continue,
            _ => Self::HandOff,
        }
    }
}

/// How far a path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// Not taken yet.
    Next,
    /// Taken.
    Taken,
    /// Taken to a stage that runs now.
    Live,
    /// Taken because something failed.
    Failed,
    /// Taken back.
    Looped,
}

impl Path {
    /// The words on it.
    pub(crate) fn text(&self) -> String {
        let count = match (self.taken, self.max) {
            (0, Some(max)) if self.back => format!("up to {max}"),
            (n, Some(max)) if n > 0 => format!("{n} of {max}"),
            (n, None) if self.back && n > 1 => format!("×{n}"),
            _ => String::new(),
        };
        let on = match self.on.as_str() {
            "pass" => String::new(),
            "fail" => "on fail".to_owned(),
            other => other.replace('_', " "),
        };
        let kind = match self.kind {
            Kind::HandOff => "",
            Kind::Collaborate => "collaborate",
            Kind::Continue => "same agent",
        };
        match (on.is_empty(), count.is_empty()) {
            (true, true) => kind.to_owned(),
            (true, _) => count,
            (false, true) => on,
            // Short on room: how often says more than when.
            (false, false) if self.back => format!("{on} · {count}"),
            (false, false) => on,
        }
    }
}

/// A workflow run, a delivery: anything with stages and paths, in lanes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Graph {
    /// The lanes' headings.
    pub(crate) heads: Vec<Head>,
    /// The lanes' units and links, for [`layout::plan`].
    pub(crate) lanes: Vec<layout::Lane>,
    /// What each lane's links are about.
    pub(crate) paths: Vec<Vec<Path>>,
    /// Every node.
    pub(crate) nodes: Vec<Node>,
}

/// Whether a stage with this status is behind the track.
fn over(status: &str) -> bool {
    matches!(status, "passed" | "skipped")
}

impl Graph {
    /// How far `wire` is.
    pub(crate) fn state(&self, wire: &layout::Wire) -> State {
        let Some((path, link)) = self
            .paths
            .get(wire.lane)
            .and_then(|p| p.get(wire.link))
            .zip(
                self.lanes
                    .get(wire.lane)
                    .and_then(|l| l.links.get(wire.link)),
            )
        else {
            return State::Next;
        };
        let started = |s: &str| s != "not_started" && s != "pending";
        let members = |unit: usize, one: Option<usize>| -> Vec<&str> {
            let all = match one {
                Some(n) => vec![n],
                None => self.lanes[wire.lane]
                    .units
                    .get(unit)
                    .map(|u| u.nodes.clone())
                    .unwrap_or_default(),
            };
            all.into_iter()
                .filter_map(|n| self.nodes.get(n))
                .map(|n| n.status.as_str())
                .collect()
        };
        if path.back {
            return if path.taken > 0 {
                State::Looped
            } else {
                State::Next
            };
        }
        let to = members(link.to, wire.to);
        let live = to.contains(&"running");
        if path.on != "pass" {
            return match (path.taken, path.on.as_str()) {
                (0, _) => State::Next,
                (_, "fail") => State::Failed,
                _ if live => State::Live,
                _ => State::Taken,
            };
        }
        let from = members(link.from, wire.from);
        if !from.iter().all(|s| over(s)) || !to.iter().any(|s| started(s)) {
            State::Next
        } else if live {
            State::Live
        } else {
            State::Taken
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_says_when_and_how_often() {
        let path = |on: &str, back, taken, max| {
            Path {
                on: on.into(),
                back,
                taken,
                max,
                kind: Kind::HandOff,
            }
            .text()
        };
        let kind = |kind, on: &str| {
            Path {
                on: on.into(),
                kind,
                ..Path::default()
            }
            .text()
        };
        assert_eq!(kind(Kind::Continue, "pass"), "same agent");
        assert_eq!(kind(Kind::Collaborate, "pass"), "collaborate");
        assert_eq!(kind(Kind::Collaborate, "fail"), "on fail");
        assert_eq!(Kind::of("continue"), Kind::Continue);
        assert_eq!(Kind::of(""), Kind::HandOff);
        assert_eq!(path("pass", false, 0, None), "");
        assert_eq!(path("pass", true, 0, Some(3)), "up to 3");
        assert_eq!(path("pass", true, 1, Some(3)), "1 of 3");
        assert_eq!(path("fail", false, 2, None), "on fail");
        assert_eq!(path("needs_work", true, 1, Some(2)), "needs work · 1 of 2");
    }
}
