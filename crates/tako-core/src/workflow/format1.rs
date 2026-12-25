//! Format 1, the workflow JSON before graphs per profile. Published versions are never
//! rewritten, so tasks and copies from then still have it; it is only read, and [`upgrade`]d to
//! a [`Graph`] in memory. Nothing writes it any more.
//!
//! The graph lists stages in order; a stage without a pass transition goes on to the next node
//! in that order. Transitions add branches and loops, and a "run together" group runs its
//! stages one after the other.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::doc::{Edge, EdgeKind, Graph, Group, LEAD};
use super::handoff::START;
use super::{Condition, END, Stage, StageType};

/// The `format` such a graph has.
pub const FORMAT: u32 = 1;

/// A move from one node to another.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// A stage or group key.
    pub from: String,
    /// A stage or group key, or [`END`].
    pub to: String,
    /// When it is taken.
    pub on: Condition,
    /// How many times this edge may be taken in one run.
    #[serde(default)]
    pub max_attempts: Option<u32>,
}

/// A "run together" group.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Together {
    /// Unique among stage and group keys.
    pub key: String,
    /// What the builder showed.
    pub name: String,
    /// The member stages.
    pub stages: Vec<String>,
}

/// A template of your own for one way into a stage.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    /// The stage or group before, or [`START`].
    pub from: String,
    /// The stage that receives it.
    pub to: String,
    /// What it receives. Empty passes nothing.
    pub template: String,
}

/// A format 1 graph.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Format1 {
    /// [`FORMAT`].
    pub format: u32,
    /// The stages in builder order; the first node starts the track.
    pub stages: Vec<Stage>,
    /// Branches and loops on top of the stage order.
    #[serde(default)]
    pub transitions: Vec<Transition>,
    /// Stages that run together.
    #[serde(default)]
    pub parallel: Vec<Together>,
    /// Templates of your own; any other way in uses its built-in one.
    #[serde(default)]
    pub handoffs: Vec<Handoff>,
}

impl Format1 {
    /// The node `stage` runs in: its group, or itself.
    fn node_of<'g>(&'g self, stage: &'g str) -> &'g str {
        self.parallel
            .iter()
            .find(|g| g.stages.iter().any(|s| s == stage))
            .map_or(stage, |g| g.key.as_str())
    }

    /// The run nodes in order: each stage outside a group, and each group at its first member's
    /// place.
    fn nodes(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for stage in &self.stages {
            let node = self.node_of(&stage.key);
            if !out.contains(&node) {
                out.push(node);
            }
        }
        out
    }

    /// The stages of the group `node`, in builder order; none for a stage.
    fn members<'g>(&'g self, node: &'g str) -> impl Iterator<Item = &'g String> {
        self.stages
            .iter()
            .map(|s| &s.key)
            .filter(move |k| k.as_str() != node && self.node_of(k) == node)
    }

    /// Every move out of `node` with its maximum of tries: its transitions, and on pass the
    /// next node in order when none says otherwise.
    fn moves(&self, node: &str) -> Vec<(Condition, &str, Option<u32>)> {
        let mut out: Vec<(Condition, &str, Option<u32>)> = self
            .transitions
            .iter()
            .filter(|t| t.from == node)
            .map(|t| (t.on.clone(), t.to.as_str(), t.max_attempts))
            .collect();
        if !out.iter().any(|m| m.0 == Condition::Pass) {
            let nodes = self.nodes();
            let next = nodes
                .iter()
                .position(|n| *n == node)
                .and_then(|i| nodes.get(i + 1))
                .copied();
            out.insert(0, (Condition::Pass, next.unwrap_or(END), None));
        }
        out
    }

    /// Your own template from node `from` into node `to`, whose first stage carries it.
    fn template(&self, from: &str, to: &str) -> String {
        let first = self.stages.iter().find(|s| self.node_of(&s.key) == to);
        self.handoffs
            .iter()
            .find(|h| h.from == from && first.is_some_and(|s| s.key == h.to))
            .map_or_else(String::new, |h| reword(&h.template))
    }
}

/// The stages the group `node` of the stored workflow `json` had, in order: a track that was
/// waiting on it when Tako was updated may find them as separate stages. Empty when `json` isn't
/// format 1 or has no such group.
#[must_use]
pub fn group_stages(json: &str, node: &str) -> Vec<String> {
    match serde_json::from_str::<Format1>(json) {
        Ok(old) if old.format == FORMAT => old.members(node).cloned().collect(),
        _ => Vec::new(),
    }
}

/// A format 1 template in format 2's words: `from.name` is `prev.stage`, and every other
/// `from.` is `prev.`. Text that doesn't parse is kept as it is.
fn reword(template: &str) -> String {
    let Ok(pieces) = crate::placeholder::parse(template) else {
        return template.to_owned();
    };
    let mut out = String::new();
    for piece in pieces {
        match piece {
            crate::placeholder::Piece::Text(t) => out.push_str(t),
            crate::placeholder::Piece::Var { name, .. } => {
                let name = match name.strip_prefix("from.") {
                    Some("name") => "prev.stage".to_owned(),
                    Some(rest) => format!("prev.{rest}"),
                    None => name.to_owned(),
                };
                out.push_str("{{");
                out.push_str(&name);
                out.push_str("}}");
            }
        }
    }
    out
}

/// A format 1 graph as a format 2 graph that runs the same way.
///
/// - The stage order, the transitions and the templates become edges; a way in without a
///   template of its own gets its kind's built-in one.
/// - A stage without a role gets [`LEAD`], who ran it before.
/// - A "run together" group becomes a group when its stages share a role; otherwise its stages
///   stay separate and run in order, as they did.
/// - An edge between two stages is a Collaborate edge: before, every agent on a task could ask
///   any other, and the ones that hand work to each other still can.
/// - A template no transition used is dropped.
#[must_use]
pub fn upgrade(old: &Format1) -> Graph {
    let mut graph = Graph {
        stages: old.stages.clone(),
        groups: Vec::new(),
        edges: Vec::new(),
    };
    for stage in &mut graph.stages {
        if stage.role.is_none() && stage.stage_type != StageType::HumanApproval {
            stage.role = Some(LEAD.to_owned());
        }
    }
    // Where an old node is entered and left in the new graph.
    let mut entry: BTreeMap<&str, String> = BTreeMap::new();
    let mut exit: BTreeMap<&str, String> = BTreeMap::new();
    for p in &old.parallel {
        let members: Vec<String> = graph
            .stages
            .iter()
            .filter(|s| p.stages.contains(&s.key))
            .map(|s| s.key.clone())
            .collect();
        let (Some(first), Some(last)) = (members.first(), members.last()) else {
            continue;
        };
        let roles: BTreeSet<Option<&str>> = members
            .iter()
            .filter_map(|k| graph.stage(k))
            .map(|s| s.role.as_deref())
            .collect();
        let role = match roles.iter().next() {
            Some(Some(role)) if roles.len() == 1 && members.len() >= 2 => Some((*role).to_owned()),
            _ => None,
        };
        let kind = if role.is_some() {
            EdgeKind::Continue
        } else {
            EdgeKind::HandOff
        };
        for pair in members.windows(2) {
            graph.edges.push(Edge {
                kind,
                ..Edge::new(&pair[0], &pair[1])
            });
        }
        if let Some(role) = role {
            for stage in &mut graph.stages {
                if members.contains(&stage.key) {
                    stage.role = None;
                }
            }
            entry.insert(&p.key, p.key.clone());
            exit.insert(&p.key, p.key.clone());
            graph.groups.push(Group {
                key: p.key.clone(),
                name: p.name.clone(),
                role,
                stages: members,
            });
        } else {
            entry.insert(&p.key, first.clone());
            exit.insert(&p.key, last.clone());
        }
    }
    let enter = |node: &str| entry.get(node).cloned().unwrap_or_else(|| node.to_owned());
    let leave = |node: &str| exit.get(node).cloned().unwrap_or_else(|| node.to_owned());
    let nodes = old.nodes();
    if let Some(first) = nodes.first() {
        graph.edges.push(Edge {
            template: old.template(START, first),
            ..Edge::new(START, &enter(first))
        });
    }
    for node in &nodes {
        // A "run together" group that is now separate stages: any of them could end it another
        // way than by passing.
        let split: Vec<&String> = old
            .members(node)
            .filter(|_| graph.group(node).is_none())
            .collect();
        for (on, to, max_tries) in old.moves(node) {
            let between = to != END && to != *node;
            let from: Vec<String> = if on == Condition::Pass || split.is_empty() {
                vec![leave(node)]
            } else {
                split.iter().map(|k| (*k).clone()).collect()
            };
            for from in from {
                graph.edges.push(Edge {
                    kind: if between {
                        EdgeKind::Collaborate
                    } else {
                        EdgeKind::HandOff
                    },
                    on: on.clone(),
                    max_tries,
                    template: old.template(node, to),
                    ..Edge::new(&from, &if to == END { END.to_owned() } else { enter(to) })
                });
            }
        }
    }
    graph.fill_templates();
    graph
}
