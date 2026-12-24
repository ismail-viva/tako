//! Who may message whom: the one rule the daemon applies to every message between agents.
//!
//! Checked in this order, and refused when nothing allows it:
//!
//! 1. Sender and receiver are on the same task. Otherwise refused, always. (Two sessions that
//!    have no task at all may talk; they are outside every workflow.)
//! 2. It is a reply to a message the sender received.
//! 3. The sender's stage is Open.
//! 4. A Collaborate edge joins the sender's stage or group to the receiver's, in one workspace.
//! 5. Both lead their workspace, and the workspaces differ.
//! 6. The receiver leads the sender's own workspace.
//!
//! The rule is pure: the daemon says who the two are ([`Party`]) and whether the message is a
//! reply, and gets the answer and its reason.

use super::doc::{EdgeKind, Graph};

/// One side of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Party<'a> {
    /// The task its session works on; `None` for a session opened without one.
    pub task: Option<&'a str>,
    /// The workspace it works in on that task.
    pub workspace: Option<&'a str>,
    /// The stages it stands for in its workspace's graph: for a sender the stage it is running
    /// (every stage its role runs when it is between stages), for a receiver every stage its
    /// role runs.
    pub stages: &'a [&'a str],
    /// It leads its workspace on the task: the lead, or the first stage's agent where the
    /// workspace has no lead.
    pub lead: bool,
}

/// Why a message is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Allowed {
    /// Neither session has a task.
    NoTask,
    /// It answers a message the sender received.
    Reply,
    /// The sender's stage is Open.
    Open,
    /// A Collaborate edge joins the two.
    Collaborate,
    /// Both lead their workspace.
    Leads,
    /// The receiver leads the sender's workspace.
    OwnLead,
}

/// Why a message is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Refused {
    /// The two are not on the same task.
    #[error("you can only message agents on your own task")]
    OtherTask,
    /// Nothing in the workflow lets the sender start this conversation.
    #[error("the workflow has no way from your stage to that agent")]
    NoRoute,
}

/// Whether any of `stages` is an Open stage.
#[must_use]
pub fn is_open(graph: &Graph, stages: &[&str]) -> bool {
    stages
        .iter()
        .any(|k| graph.stage(k).is_some_and(|s| s.open))
}

/// The nodes a Collaborate edge joins to any of `stages`, in either direction, in edge order.
#[must_use]
pub fn partners<'g>(graph: &'g Graph, stages: &[&str]) -> Vec<&'g str> {
    let mine: Vec<&str> = stages.iter().map(|k| graph.node_of(k)).collect();
    let mut out: Vec<&str> = Vec::new();
    for e in graph
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Collaborate)
    {
        let other = if mine.contains(&e.from.as_str()) {
            e.to.as_str()
        } else if mine.contains(&e.to.as_str()) {
            e.from.as_str()
        } else {
            continue;
        };
        if !mine.contains(&other) && !out.contains(&other) {
            out.push(other);
        }
    }
    out
}

/// Whether `from` may send `to` a message. `graph` is the graph of the sender's workspace on
/// the task, when it has one; `reply` says the message answers one the sender received from
/// the receiver.
///
/// # Errors
///
/// [`Refused`], with the reason.
pub fn may_message(
    graph: Option<&Graph>,
    from: &Party<'_>,
    to: &Party<'_>,
    reply: bool,
) -> Result<Allowed, Refused> {
    if from.task != to.task {
        return Err(Refused::OtherTask);
    }
    if from.task.is_none() {
        return Ok(Allowed::NoTask);
    }
    if reply {
        return Ok(Allowed::Reply);
    }
    let same_workspace = from.workspace.is_some() && from.workspace == to.workspace;
    if let Some(graph) = graph {
        if is_open(graph, from.stages) {
            return Ok(Allowed::Open);
        }
        if same_workspace {
            let reach = partners(graph, from.stages);
            if to.stages.iter().any(|k| reach.contains(&graph.node_of(k))) {
                return Ok(Allowed::Collaborate);
            }
        }
    }
    if from.lead && to.lead && !same_workspace {
        return Ok(Allowed::Leads);
    }
    if to.lead && same_workspace {
        return Ok(Allowed::OwnLead);
    }
    Err(Refused::NoRoute)
}
