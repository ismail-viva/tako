//! What the Activity feed says beyond `activity_log`: who and what each entry is about
//! ([`Lookup::fill`]), and what agents did with their tools ([`tools`]).

use std::collections::{HashMap, VecDeque};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use tako_core::workflow::{Profile, WorkflowDoc};
use tako_proto::feed::{
    FeedApproval, FeedCall, FeedCheck, FeedCopy, FeedDetail, FeedMessage, FeedStage, FeedStep,
    FeedTools, LINE_MAX, TEXT_MAX, TOOLS_SPAN_MS,
};
use tako_proto::setup::{FeedEntry, FeedParams};

/// The sessions whose tool calls are read, the ones that worked last.
const SESSIONS: i64 = 12;
/// The newest transcript entries read of each.
const ENTRIES: i64 = 240;

/// One attempt of a stage of a track.
#[derive(Debug, Clone)]
struct Attempt {
    id: String,
    key: String,
    number: i64,
    status: String,
    error: Option<String>,
    agent: Option<String>,
    started: Option<i64>,
    finished: Option<i64>,
}

/// A track: its workflow's stages (key, name) and every attempt, oldest first.
#[derive(Debug, Default)]
struct Track {
    workspace: String,
    stages: Vec<(String, String)>,
    attempts: Vec<Attempt>,
}

/// Reads what entries are about, each track once.
pub(super) struct Lookup<'c> {
    c: &'c Connection,
    tracks: HashMap<String, Track>,
    titles: HashMap<String, Option<String>>,
}

fn cut(s: String, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s,
    }
}

impl<'c> Lookup<'c> {
    pub(super) fn new(c: &'c Connection) -> Self {
        Self {
            c,
            tracks: HashMap::new(),
            titles: HashMap::new(),
        }
    }

    /// Adds the task's title, the agent and the details to `e`.
    pub(super) fn fill(&mut self, e: &mut FeedEntry) -> Result<()> {
        if let Some(task) = &e.task_id {
            let title = match self.titles.get(task) {
                Some(t) => t.clone(),
                None => {
                    let t: Option<String> = self
                        .c
                        .prepare_cached("SELECT title FROM task WHERE id = ?1")?
                        .query_row([task], |r| r.get(0))
                        .optional()?;
                    self.titles.insert(task.clone(), t.clone());
                    t
                }
            };
            e.title = title;
        }
        match e.entity_type.as_str() {
            "session" => {
                e.agent = self
                    .c
                    .prepare_cached(
                        "SELECT a.name FROM agent_session s JOIN agent a ON a.id = s.agent_id
                         WHERE s.id = ?1",
                    )?
                    .query_row([&e.entity_id], |r| r.get(0))
                    .optional()?;
            }
            "message" => self.message(e)?,
            "check_run" => self.check(e)?,
            "approval" => self.approval(e)?,
            "task" if e.action.starts_with("stage.") => self.stage(e)?,
            _ => {}
        }
        Ok(())
    }

    fn message(&self, e: &mut FeedEntry) -> Result<()> {
        let row = self
            .c
            .prepare_cached(
                "SELECT m.kind, a.name, substr(m.body, 1, ?2), m.created_at FROM message m
                   LEFT JOIN agent_session s ON s.id = m.from_session_id
                   LEFT JOIN agent a ON a.id = s.agent_id
                 WHERE m.id = ?1",
            )?
            .query_row(params![e.entity_id, chars(TEXT_MAX)], |r| {
                Ok(FeedMessage {
                    kind: r.get(0)?,
                    from: r.get(1)?,
                    body: r.get(2)?,
                    sent_at: r.get(3)?,
                    copies: Vec::new(),
                })
            })
            .optional()?;
        let Some(mut m) = row else { return Ok(()) };
        m.body = cut(m.body, TEXT_MAX);
        m.copies = self
            .c
            .prepare_cached(
                "SELECT a.name, s.handle, d.state, d.delivered_at, d.read_at, d.error
                 FROM delivery d
                   LEFT JOIN agent_session s ON s.id = d.recipient_session_id
                   LEFT JOIN agent a ON a.id = s.agent_id
                 WHERE d.message_id = ?1 ORDER BY d.rowid",
            )?
            .query_map([&e.entity_id], |r| {
                Ok(FeedCopy {
                    agent: r.get(0)?,
                    handle: r.get(1)?,
                    state: r.get(2)?,
                    delivered_at: r.get(3)?,
                    read_at: r.get(4)?,
                    error: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        e.agent.clone_from(&m.from);
        e.detail = Some(FeedDetail::Message(m));
        Ok(())
    }

    fn check(&self, e: &mut FeedEntry) -> Result<()> {
        let row = self
            .c
            .prepare_cached(
                "SELECT k.kind, k.summary, substr(k.details, 1, ?2), s.handle, a.name
                 FROM check_run k
                   LEFT JOIN agent_session s ON s.id = k.session_id
                   LEFT JOIN agent a ON a.id = s.agent_id
                 WHERE k.id = ?1",
            )?
            .query_row(params![e.entity_id, chars(TEXT_MAX)], |r| {
                Ok((
                    FeedCheck {
                        kind: r.get(0)?,
                        summary: r.get(1)?,
                        details: r.get(2)?,
                    },
                    r.get::<_, Option<String>>(3)?,
                    r.get(4)?,
                ))
            })
            .optional()?;
        if let Some((mut check, handle, agent)) = row {
            check.summary = cut(check.summary, TEXT_MAX);
            check.details = check.details.map(|d| cut(d, TEXT_MAX));
            e.session = handle;
            e.agent = agent;
            e.detail = Some(FeedDetail::Check(check));
        }
        Ok(())
    }

    fn approval(&self, e: &mut FeedEntry) -> Result<()> {
        let row = self
            .c
            .prepare_cached(
                "SELECT p.type, p.title, p.options_json, p.status, p.answer, s.handle, a.name
                 FROM approval p
                   LEFT JOIN agent_session s ON s.id = p.session_id
                   LEFT JOIN agent a ON a.id = ifnull(p.requested_by_agent_id, s.agent_id)
                 WHERE p.id = ?1",
            )?
            .query_row([&e.entity_id], |r| {
                let options: Option<String> = r.get(2)?;
                Ok((
                    FeedApproval {
                        kind: r.get(0)?,
                        title: r.get(1)?,
                        options: options
                            .and_then(|o| serde_json::from_str(&o).ok())
                            .unwrap_or_default(),
                        status: r.get(3)?,
                        answer: r.get(4)?,
                    },
                    r.get::<_, Option<String>>(5)?,
                    r.get(6)?,
                ))
            })
            .optional()?;
        if let Some((approval, handle, agent)) = row {
            e.session = handle;
            e.agent = agent;
            e.detail = Some(FeedDetail::Approval(approval));
        }
        Ok(())
    }

    /// The attempt a `stage.*` entry is about. Its data names the stage and the attempt, and the
    /// track only when it started; two workspaces can run the same stage, so the attempt whose
    /// time is closest is the one.
    fn stage(&mut self, e: &mut FeedEntry) -> Result<()> {
        let data: serde_json::Value = e
            .data_json
            .as_deref()
            .and_then(|d| serde_json::from_str(d).ok())
            .unwrap_or_default();
        let (Some(key), Some(attempt)) = (data["stage"].as_str(), data["attempt"].as_i64()) else {
            return Ok(());
        };
        let started = e.action == "stage.started";
        let found: Option<(String, String)> = self
            .c
            .prepare_cached(
                "SELECT x.id, x.workspace_execution_id FROM stage_execution x
                   JOIN workspace_execution we ON we.id = x.workspace_execution_id
                   JOIN task_workspace tw ON tw.id = we.task_workspace_id
                 WHERE tw.task_id = ?1 AND x.stage_key = ?2 AND x.attempt = ?3
                   AND (NOT ?5 OR we.id = ?6)
                 ORDER BY abs(ifnull(iif(?5, x.started_at, x.finished_at), x.created_at) - ?4)
                 LIMIT 1",
            )?
            .query_row(
                params![
                    e.entity_id,
                    key,
                    attempt,
                    e.created_at,
                    started,
                    data["track"].as_str()
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((id, track)) = found else {
            return Ok(());
        };
        if !self.tracks.contains_key(&track) {
            let read = self.track(&track)?;
            self.tracks.insert(track.clone(), read);
        }
        let Some(track) = self.tracks.get(&track) else {
            return Ok(());
        };
        let Some(at) = track.attempts.iter().find(|a| a.id == id) else {
            return Ok(());
        };
        let then = match e.action.as_str() {
            "stage.started" => "running",
            "stage.waiting" => "waiting",
            _ => at.status.as_str(),
        };
        e.agent.clone_from(&at.agent);
        e.detail = Some(FeedDetail::Stage(FeedStage {
            name: track.name(key),
            attempt,
            status: at.status.clone(),
            error: at.error.clone().map(|x| cut(x, TEXT_MAX)),
            workspace: track.workspace.clone(),
            steps: track.steps(key, then, at, e.created_at),
        }));
        Ok(())
    }

    fn track(&self, id: &str) -> Result<Track> {
        let row: Option<(String, String, String)> = self
            .c
            .prepare_cached(
                "SELECT w.name, v.graph_json, er.profile FROM workspace_execution we
                   JOIN execution_run er ON er.id = we.run_id
                   JOIN task_workspace tw ON tw.id = we.task_workspace_id
                   JOIN workspace w ON w.id = tw.workspace_id
                   JOIN workflow_version v ON v.id = we.workflow_version_id
                 WHERE we.id = ?1",
            )?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some((workspace, graph, profile)) = row else {
            return Ok(Track::default());
        };
        // A graph this version can't read only costs the entry its strip of stages.
        let profile: Profile = profile.parse().unwrap_or_default();
        let stages = WorkflowDoc::from_json(&graph)
            .map(|d| {
                let stages = d.graph_for(profile).stages.iter();
                stages.map(|s| (s.key.clone(), s.name.clone())).collect()
            })
            .unwrap_or_default();
        let attempts = self
            .c
            .prepare_cached(
                "SELECT x.id, x.stage_key, x.attempt, x.status, x.error, a.name, x.started_at,
                        x.finished_at
                 FROM stage_execution x LEFT JOIN agent a ON a.id = x.agent_id
                 WHERE x.workspace_execution_id = ?1 ORDER BY x.id",
            )?
            .query_map([id], |r| {
                Ok(Attempt {
                    id: r.get(0)?,
                    key: r.get(1)?,
                    number: r.get(2)?,
                    status: r.get(3)?,
                    error: r.get(4)?,
                    agent: r.get(5)?,
                    started: r.get(6)?,
                    finished: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Track {
            workspace,
            stages,
            attempts,
        })
    }
}

impl Track {
    fn name(&self, key: &str) -> String {
        self.stages
            .iter()
            .find(|(k, _)| k == key)
            .map_or_else(|| key.replace('_', " "), |(_, n)| n.clone())
    }

    /// The stages as they stood at `when`: `here` (the attempt `at`) as `then`.
    fn steps(&self, here: &str, then: &str, at: &Attempt, when: i64) -> Vec<FeedStep> {
        self.stages
            .iter()
            .map(|(key, name)| {
                let on = key == here;
                let last = if on {
                    Some(at)
                } else {
                    self.attempts
                        .iter()
                        .filter(|a| a.key == *key && a.started.is_some_and(|s| s <= when))
                        .max_by_key(|a| a.number)
                };
                let finished = last.and_then(|a| a.finished).filter(|f| *f <= when);
                FeedStep {
                    name: name.clone(),
                    status: match last {
                        _ if on => then.to_owned(),
                        None => "not_started".to_owned(),
                        Some(a) if finished.is_some() => a.status.clone(),
                        Some(_) => "running".to_owned(),
                    },
                    agent: last.and_then(|a| a.agent.clone()),
                    started_at: last.and_then(|a| a.started),
                    finished_at: finished,
                    here: on,
                }
            })
            .collect()
    }
}

fn chars(n: usize) -> i64 {
    // One more, so `cut` can tell that there was more.
    i64::try_from(n).map_or(i64::MAX, |n| n + 1)
}

/// What a session's row says of itself.
struct Session {
    id: String,
    handle: String,
    running: bool,
    agent: String,
    task_key: Option<String>,
}

/// What agents did with their tools since `since`, newest first: one row per session and
/// [`TOOLS_SPAN_MS`], from the newest entries of the sessions that worked last.
pub(super) fn tools(c: &Connection, p: &FeedParams, since: i64) -> Result<Vec<FeedTools>> {
    let sessions: Vec<Session> = c
        .prepare_cached(
            "SELECT s.id, s.handle, s.status = 'running', a.name, t.key FROM agent_session s
               JOIN agent a ON a.id = s.agent_id
               LEFT JOIN task t ON t.id = s.task_id
             WHERE (?1 IS NULL OR s.project_id = ?1) AND (?2 IS NULL OR s.task_id = ?2)
               AND (?3 IS NULL OR s.agent_id = ?3)
             ORDER BY max(ifnull(s.last_output_at, 0), ifnull(s.started_at, 0)) DESC, s.rowid DESC
             LIMIT ?4",
        )?
        .query_map(
            params![p.project_id, p.task_id, p.agent_id, SESSIONS],
            |r| {
                Ok(Session {
                    id: r.get(0)?,
                    handle: r.get(1)?,
                    running: r.get(2)?,
                    agent: r.get(3)?,
                    task_key: r.get(4)?,
                })
            },
        )?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for s in sessions {
        rows(c, &s, since, &mut out)?;
    }
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.session.cmp(&a.session)));
    Ok(out)
}

fn rows(c: &Connection, s: &Session, since: i64, out: &mut Vec<FeedTools>) -> Result<()> {
    let mut entries: Vec<(String, i64, FeedCall)> = c
        .prepare_cached(
            "SELECT kind, ts, tool_name, file_path, substr(summary, 1, ?3) FROM transcript_entry
             WHERE session_id = ?1 ORDER BY seq DESC LIMIT ?2",
        )?
        .query_map(params![s.id, ENTRIES, chars(LINE_MAX)], |r| {
            let at = r.get(1)?;
            Ok((
                r.get(0)?,
                at,
                FeedCall {
                    tool: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    file: r.get(3)?,
                    summary: cut(r.get(4)?, LINE_MAX),
                    at,
                    took_ms: None,
                    ok: None,
                },
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    entries.reverse();
    // Results come in the order of their calls, also when a turn makes several at once.
    let (mut calls, mut waiting) = (Vec::<FeedCall>::new(), VecDeque::<usize>::new());
    for (kind, at, call) in entries {
        match kind.as_str() {
            "tool_call" => {
                waiting.push_back(calls.len());
                calls.push(call);
            }
            "tool_result" => {
                if let Some(x) = waiting.pop_front().and_then(|i| calls.get_mut(i)) {
                    x.took_ms = Some((at - x.at).max(0));
                    // The parsers start a failed result's summary with "error".
                    let head = call.summary.get(..5).unwrap_or_default();
                    x.ok = Some(!head.eq_ignore_ascii_case("error"));
                }
            }
            // A turn that ended leaves nothing to answer.
            "user_input" => waiting.clear(),
            _ => {}
        }
    }
    let open = s.running && calls.last().is_some_and(|x| x.ok.is_none()) && !waiting.is_empty();
    let first = out.len();
    for call in calls.into_iter().filter(|x| x.at > 0 && x.at >= since) {
        let slot = call.at.div_euclid(TOOLS_SPAN_MS);
        match out[first..].last_mut() {
            Some(row) if row.slot == slot => {
                row.at = row.at.max(call.at);
                row.calls.push(call);
            }
            _ => out.push(FeedTools {
                session: s.id.clone(),
                handle: s.handle.clone(),
                agent: s.agent.clone(),
                task_key: s.task_key.clone(),
                slot,
                at: call.at,
                running: false,
                calls: vec![call],
            }),
        }
    }
    if open && let Some(row) = out[first..].last_mut() {
        row.running = true;
    }
    Ok(())
}
