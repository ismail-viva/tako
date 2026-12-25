//! What happened in one stage or delivery step, newest first: the agent's steps, its commits,
//! what it asked and was told, and how it began and ended. Pure and tested here.

use tako_proto::detail::{Detail, DetailDelivery, DetailStage, DetailTrack};

use super::graph::{ago, step_status};
use super::stage::first_line;

/// What a moment is about, for its icon and colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// A file was changed.
    Edit,
    /// Something was read or searched.
    Read,
    /// A command ran.
    Run,
    /// The agent said something, or planned.
    Say,
    /// A commit.
    Commit,
    /// A question, to you or from an agent.
    Ask,
    /// An answer of yours.
    Answer,
    /// It began.
    Start,
    /// It went well.
    Good,
    /// It went wrong.
    Bad,
}

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Moment {
    /// What about.
    pub(crate) what: What,
    /// In words, with inline code as Markdown.
    pub(crate) text: String,
    /// When: `now`, `2m ago`.
    pub(crate) when: String,
}

/// The time of each, and the moment.
type Timed = (i64, What, String);

fn newest_first(now: i64, mut all: Vec<Timed>, going: bool) -> Vec<Moment> {
    // Stable: what comes later in a tie happened later.
    all.sort_by_key(|(at, ..)| *at);
    all.into_iter()
        .rev()
        .enumerate()
        .map(|(i, (at, what, text))| Moment {
            what,
            text,
            // The step it is at goes on until the next one.
            when: if going && i == 0 && now - at < 120_000 {
                "now".into()
            } else {
                ago(now, at)
            },
        })
        .collect()
}

/// What happened in attempt `shown` (from 0) of stage `s`.
pub(crate) fn stage(d: &Detail, t: &DetailTrack, s: &DetailStage, shown: usize) -> Vec<Moment> {
    let Some(a) = t
        .attempts
        .iter()
        .filter(|a| a.stage_key == s.key)
        .nth(shown)
    else {
        return Vec::new();
    };
    let mut all: Vec<Timed> = Vec::new();
    let from = t
        .handoffs
        .iter()
        .rev()
        .find(|h| h.to_id.as_deref() == Some(a.id.as_str()))
        .and_then(|h| h.from_agent.clone())
        .filter(|from| a.agent.as_ref() != Some(from));
    if let Some(at) = a.started_at {
        let who = a.agent.as_deref().unwrap_or("Tako");
        let text = match from {
            Some(from) => format!("{who} got the work from {from}"),
            None if s.manual => "It came to you".to_owned(),
            None => format!("{who} started"),
        };
        all.push((at, What::Start, text));
    }
    all.extend(a.steps.iter().map(|x| {
        let what = match x.kind.as_str() {
            "edit" => What::Edit,
            "read" | "search" => What::Read,
            "run" => What::Run,
            _ => What::Say,
        };
        // What it works on stands out, as code.
        let text = match x.text.split_once(' ') {
            Some((verb, rest)) if !matches!(what, What::Say) && !rest.contains('`') => {
                format!("{verb} `{rest}`")
            }
            _ => x.text.clone(),
        };
        (x.at, what, text)
    }));
    all.extend(
        d.workspaces
            .iter()
            .flat_map(|w| &w.commits)
            .filter(|k| k.stage.as_deref() == Some(a.id.as_str()) && k.dropped_at.is_none())
            .map(|k| {
                (
                    k.committed_at,
                    What::Commit,
                    format!("Committed “{}”", k.subject),
                )
            }),
    );
    for p in d
        .approvals
        .iter()
        .filter(|p| p.stage.as_deref() == Some(a.id.as_str()))
    {
        all.push((p.created_at, What::Ask, format!("Asked you: {}", p.title)));
        if let Some(at) = p.decided_at {
            let said = p.answer.as_deref().or(p.decision_note.as_deref());
            let text = match said.map(first_line).filter(|s| !s.is_empty()) {
                Some(said) => format!("You answered: {said}"),
                None => format!(
                    "You {}",
                    if p.status == "approved" {
                        "said yes"
                    } else {
                        "said no"
                    }
                ),
            };
            all.push((at, What::Answer, text));
        }
    }
    if let Some(at) = a.finished_at {
        let why = a.error.as_deref().map(first_line).unwrap_or_default();
        let (what, text) = match a.status.as_str() {
            "passed" => (What::Good, "Finished".to_owned()),
            "skipped" => (What::Good, "Skipped".to_owned()),
            "timed_out" => (What::Bad, "Ran out of time".to_owned()),
            "cancelled" => (What::Bad, "Stopped".to_owned()),
            _ if why.is_empty() => (What::Bad, "Failed".to_owned()),
            _ => (What::Bad, format!("Failed: {why}")),
        };
        all.push((at, what, text));
    }
    newest_first(d.now, all, a.status == "running")
}

/// What happened in step `i` of the delivery `run`.
pub(crate) fn step(d: &Detail, run: &DetailDelivery, i: usize) -> Vec<Moment> {
    let Some(s) = run.steps.get(i) else {
        return Vec::new();
    };
    let status = step_status(run, s);
    let mut all: Vec<Timed> = Vec::new();
    if s.step == "merge_approval" {
        for p in d.approvals.iter().filter(|p| {
            p.kind == "merge" && run.started_at.is_none_or(|start| p.created_at >= start)
        }) {
            all.push((p.created_at, What::Ask, format!("Asked you: {}", p.title)));
            if let Some(at) = p.decided_at {
                let text = if p.status == "approved" {
                    "You said yes"
                } else {
                    "You said no"
                };
                all.push((at, What::Answer, text.to_owned()));
            }
        }
        return newest_first(d.now, all, false);
    }
    if let Some(at) = s.started_at {
        all.push((at, What::Start, "Tako started".to_owned()));
    }
    if let Some(at) = s.finished_at {
        all.push(match status.as_str() {
            "failed" => (at, What::Bad, "Failed".to_owned()),
            _ => (at, What::Good, "Finished".to_owned()),
        });
    }
    newest_first(d.now, all, status == "running")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_proto::detail::{DetailApproval, DetailCommit, DetailStep};

    use super::*;
    use crate::detail::runs::tests::looping;

    #[test]
    fn a_stage_tells_its_story_newest_first() {
        let mut d = looping();
        let step = |at, kind: &str, text: &str| DetailStep {
            at,
            kind: kind.into(),
            text: text.into(),
        };
        d.now = 200_000;
        let t = &mut d.runs[0].tracks[0];
        t.attempts[5].steps = vec![
            step(190_000, "run", "Running cargo test auth"),
            step(100_000, "say", "Reading the suite first"),
        ];
        d.workspaces[0].commits = vec![DetailCommit {
            subject: "Fix expiry".into(),
            stage: Some("S6".into()),
            committed_at: 150_000,
            ..DetailCommit::default()
        }];
        d.approvals = vec![DetailApproval {
            title: "Skip the slow ones?".into(),
            stage: Some("S6".into()),
            status: "answered".into(),
            answer: Some("No\nrun all".into()),
            created_at: 110_000,
            decided_at: Some(120_000),
            ..DetailApproval::default()
        }];
        let t = &d.runs[0].tracks[0];
        let said: Vec<(What, String, String)> = stage(&d, t, &t.stages[3], 1)
            .into_iter()
            .map(|m| (m.what, m.text, m.when))
            .collect();
        let say = |w, t: &str, at: &str| (w, t.to_owned(), at.to_owned());
        assert_eq!(
            said,
            [
                say(What::Run, "Running `cargo test auth`", "now"),
                say(What::Commit, "Committed “Fix expiry”", "just now"),
                say(What::Answer, "You answered: No", "1m ago"),
                say(What::Ask, "Asked you: Skip the slow ones?", "1m ago"),
                say(What::Say, "Reading the suite first", "1m ago"),
                say(What::Start, "Rex got the work from Nova", "3m ago"),
            ]
        );
        // The first attempt ended badly.
        let first = stage(&d, t, &t.stages[3], 0);
        assert_eq!(
            (first[0].what, first[0].text.as_str()),
            (What::Bad, "Failed")
        );
        assert!(stage(&d, t, &t.stages[0], 9).is_empty(), "no such attempt");
    }
}
