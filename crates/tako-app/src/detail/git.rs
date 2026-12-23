//! The Git tab: each workspace's branch, where it started, and every commit on it, with the
//! selected one's message, files and changed lines beside the list.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{ClipboardItem, Context, Keystroke};
use tako_proto::detail::{
    CommitDiff, CommitDiffParams, Detail, DetailAttempt, DetailCommit, DetailFile, DetailWorkspace,
};

use super::graph;
use super::runs::Tab;
use super::stage::{Fact, Named};
use crate::app::TakoApp;
use crate::connection::Request;
use crate::keys::{FIRST, LAST, list_step};

/// What the Git tab has picked.
#[derive(Debug, Clone)]
pub(crate) struct GitState {
    /// The workspace on show, by its place; all of them until you pick.
    pub(crate) only: Option<usize>,
    /// The selected row ([`Row::key`]); the first one until you pick.
    pub(crate) at: Option<String>,
    /// The file whose lines show, by its place.
    pub(crate) file: usize,
    /// The file's lines are unfolded.
    pub(crate) open: bool,
    /// The lines asked for last, and the answer once it is there.
    pub(crate) diff: Option<(CommitDiffParams, Option<Result<Lines, String>>)>,
    /// The list's size in the last frame.
    pub(crate) width: Rc<Cell<(f32, f32)>>,
}

impl Default for GitState {
    fn default() -> Self {
        Self {
            only: None,
            at: None,
            file: 0,
            open: true,
            diff: None,
            width: Rc::default(),
        }
    }
}

/// A file's changed lines, each with its sign (`+`, `-`, a space, or `@` for a place).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Lines {
    /// The lines.
    pub(crate) lines: Vec<(char, String)>,
    /// What to say under them, or instead of them.
    pub(crate) note: Option<&'static str>,
}

/// The most lines of a diff drawn.
const LINES: usize = 600;

/// Reads a unified diff.
pub(crate) fn lines(d: &CommitDiff) -> Lines {
    let mut out = Lines::default();
    let mut inside = false;
    for l in d.diff.lines() {
        if l.starts_with("@@") {
            inside = true;
            // `@@ -12,7 +12,9 @@ fn name()`: the new place and what git says is around it.
            let mut parts = l.splitn(3, "@@").skip(1);
            let at = parts
                .next()
                .and_then(|p| p.trim().split('+').nth(1))
                .and_then(|p| p.split(',').next())
                .unwrap_or_default();
            let around = parts.next().unwrap_or_default().trim();
            out.lines
                .push(('@', format!("line {at}  {around}").trim_end().to_owned()));
        } else if inside {
            let mut chars = l.chars();
            match chars.next() {
                Some(sign @ ('+' | '-' | ' ')) => out.lines.push((sign, chars.collect())),
                None => out.lines.push((' ', String::new())),
                // `\ No newline at end of file`.
                Some(_) => {}
            }
        } else if l.starts_with("Binary files") {
            out.note = Some("A binary file.");
        }
    }
    if d.cut || out.lines.len() > LINES {
        out.lines.truncate(LINES);
        out.note = Some("There is more: open the worktree to read all of it.");
    } else if out.lines.is_empty() && out.note.is_none() {
        out.note = Some("No changed lines.");
    }
    out
}

/// What a row of the list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Is {
    /// The merge into the base branch.
    Merge,
    /// Files that aren't committed yet.
    Working,
    /// A commit on the branch.
    Commit,
    /// A commit that was amended or rebased away.
    Gone,
    /// The commit the branch started from.
    Base,
}

/// The stage that made a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Made {
    /// `Fix, attempt 2`.
    pub(crate) name: String,
    /// The attempt's status.
    pub(crate) status: String,
    /// Its agent.
    pub(crate) agent: Option<String>,
    /// Its run (0 the newest), its node in the graph, and its attempt from the first.
    pub(crate) at: (usize, usize, usize),
}

/// One row of a workspace's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Names it across reads.
    pub(crate) key: String,
    /// What it is.
    pub(crate) is: Is,
    /// A commit's first line.
    pub(crate) title: String,
    /// Who made it: an agent when a stage did.
    pub(crate) who: String,
    /// The stage that made it.
    pub(crate) made: Option<Made>,
    /// A dim word after that.
    pub(crate) note: String,
    /// Its hash; none for uncommitted files.
    pub(crate) sha: Option<String>,
    /// How long ago, short.
    pub(crate) when: String,
    /// Lines added and removed.
    pub(crate) lines: (u32, u32),
}

/// A workspace's branch and its commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Branch {
    /// The workspace's short code.
    pub(crate) code: String,
    /// Its name.
    pub(crate) name: String,
    /// The branch it started from.
    pub(crate) base: String,
    /// The work branch.
    pub(crate) branch: String,
    /// Commits the base branch has now that the work doesn't.
    pub(crate) moved: u32,
    /// How many commits are on it.
    pub(crate) ahead: usize,
    /// It is merged.
    pub(crate) merged: bool,
    /// Lines added and removed, uncommitted ones too.
    pub(crate) lines: (u32, u32),
    /// What to list, newest first.
    pub(crate) rows: Vec<Row>,
}

/// The selected row's details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Side {
    /// Its first line.
    pub(crate) title: String,
    /// The workspace's name.
    pub(crate) place: String,
    /// What it is.
    pub(crate) is: Is,
    /// Its hash.
    pub(crate) sha: Option<String>,
    /// The work branch.
    pub(crate) branch: String,
    /// Labels and values.
    pub(crate) facts: Vec<Fact>,
    /// The rest of the message, Markdown.
    pub(crate) body: String,
    /// What it changed.
    pub(crate) files: Vec<DetailFile>,
    /// The stage that made it.
    pub(crate) made: Option<Made>,
    /// The task workspace's id.
    pub(crate) workspace: String,
}

/// A short hash.
pub(crate) fn short(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

/// `main`, or what is known of it.
fn base_name(w: &DetailWorkspace) -> String {
    w.base_branch
        .clone()
        .unwrap_or_else(|| "base branch".into())
}

fn sum(files: &[DetailFile]) -> (u32, u32) {
    files.iter().fold((0, 0), |(a, r), f| {
        (a + f.added.unwrap_or(0), r + f.removed.unwrap_or(0))
    })
}

/// The attempt `id`, with the stage's name and its place in the graph.
fn made(d: &Detail, id: &str) -> Option<Made> {
    for (run, r) in d.runs.iter().enumerate() {
        for (ti, t) in r.tracks.iter().enumerate() {
            let Some(a) = t.attempts.iter().find(|a| a.id == id) else {
                continue;
            };
            let same: Vec<&DetailAttempt> = t
                .attempts
                .iter()
                .filter(|x| x.stage_key == a.stage_key)
                .collect();
            let nth = same.iter().position(|x| x.id == id).unwrap_or(0);
            let si = t.stages.iter().position(|s| s.key == a.stage_key)?;
            let (_, stops) = graph::run(d, r);
            let node = stops.iter().position(|s| *s == (ti, si))?;
            let name = &t.stages[si].name;
            return Some(Made {
                name: if same.len() > 1 {
                    format!("{name}, attempt {}", nth + 1)
                } else {
                    name.clone()
                },
                status: a.status.clone(),
                agent: a.agent.clone(),
                at: (run, node, nth),
            });
        }
    }
    None
}

/// The stage at work in workspace `code` now.
fn working(d: &Detail, code: &str) -> Option<Made> {
    let id = d
        .runs
        .first()?
        .tracks
        .iter()
        .filter(|t| t.workspace == code)
        .flat_map(|t| &t.attempts)
        .rfind(|a| a.status == "running")
        .map(|a| a.id.clone())?;
    made(d, &id)
}

fn commit_row(d: &Detail, w: &DetailWorkspace, c: &DetailCommit) -> Row {
    let made = c.stage.as_deref().and_then(|id| made(d, id));
    let gone = c.dropped_at.is_some();
    Row {
        key: format!("{}:{}", w.code, c.sha),
        is: if gone { Is::Gone } else { Is::Commit },
        title: c.subject.clone(),
        who: made
            .as_ref()
            .and_then(|m| m.agent.clone())
            .unwrap_or_else(|| c.author.clone()),
        note: match (&c.replaced_by, gone) {
            (Some(by), _) => format!("replaced by {}", short(by)),
            (None, true) => "no longer on the branch".into(),
            _ if c.parents.contains(' ') => "a merge".into(),
            _ => String::new(),
        },
        made,
        sha: Some(c.sha.clone()),
        when: crate::dashboard::model::age(d.now, c.committed_at),
        lines: sum(&c.files),
    }
}

/// Every workspace's branch.
pub(crate) fn branches(d: &Detail) -> Vec<Branch> {
    let age = |at: Option<i64>| {
        at.map(|at| crate::dashboard::model::age(d.now, at))
            .unwrap_or_default()
    };
    d.workspaces
        .iter()
        .map(|w| {
            let mut rows = Vec::new();
            let merged = w.merged_at.is_some();
            if let Some(sha) = &w.merge_commit {
                rows.push(Row {
                    key: format!("{}:merge", w.code),
                    is: Is::Merge,
                    title: format!("Merged into {}", base_name(w)),
                    who: "Tako".into(),
                    made: None,
                    note: String::new(),
                    sha: Some(sha.clone()),
                    when: age(w.merged_at),
                    lines: (0, 0),
                });
            }
            if !merged && !w.uncommitted.is_empty() {
                let made = working(d, &w.code);
                rows.push(Row {
                    key: format!("{}:working", w.code),
                    is: Is::Working,
                    title: "Not committed yet".into(),
                    who: made
                        .as_ref()
                        .and_then(|m| m.agent.clone())
                        .unwrap_or_else(|| "In the worktree".into()),
                    note: String::new(),
                    sha: None,
                    when: if made.is_some() {
                        "now".into()
                    } else {
                        String::new()
                    },
                    made,
                    lines: sum(&w.uncommitted),
                });
            }
            rows.extend(w.commits.iter().map(|c| commit_row(d, w, c)));
            rows.push(Row {
                key: format!("{}:base", w.code),
                is: Is::Base,
                title: w
                    .base_subject
                    .clone()
                    .unwrap_or_else(|| "The commit it starts from".into()),
                who: format!("Started from {}", base_name(w)),
                made: None,
                note: w
                    .base_author
                    .as_ref()
                    .map(|a| format!("by {a}"))
                    .unwrap_or_default(),
                sha: Some(w.base_commit.clone()),
                when: age(w.base_committed_at),
                lines: (0, 0),
            });
            let live = |r: &&Row| matches!(r.is, Is::Commit | Is::Working);
            Branch {
                code: w.code.clone(),
                name: w.name.clone(),
                base: base_name(w),
                branch: w.branch.clone(),
                moved: if merged { 0 } else { w.base_moved },
                ahead: rows.iter().filter(|r| r.is == Is::Commit).count(),
                merged,
                lines: rows
                    .iter()
                    .filter(live)
                    .fold((0, 0), |a, r| (a.0 + r.lines.0, a.1 + r.lines.1)),
                rows,
            }
        })
        .collect()
}

fn fact(label: &'static str, value: impl Into<String>, to: Named) -> Fact {
    Fact {
        label,
        value: value.into(),
        to,
    }
}

/// The details of the row `key`.
pub(crate) fn side(d: &Detail, all: &[Branch], key: &str) -> Option<Side> {
    let (at, row) = all
        .iter()
        .enumerate()
        .find_map(|(i, b)| Some((i, b.rows.iter().find(|r| r.key == key)?)))?;
    let w = d.workspaces.get(at)?;
    let commit = row
        .sha
        .as_ref()
        .filter(|_| matches!(row.is, Is::Commit | Is::Gone))
        .and_then(|sha| w.commits.iter().find(|c| &c.sha == sha));
    let ago = |at: i64| graph::ago(d.now, at);
    let mut facts = Vec::new();
    let sha = row.sha.as_deref().unwrap_or_default();
    match row.is {
        Is::Base => {
            facts.push(fact("Branch", base_name(w), Named::Code));
            facts.push(fact("Commit", short(sha), Named::Code));
            if let Some(a) = &w.base_author {
                facts.push(fact("Author", a, Named::Nothing));
            }
            if let Some(at) = w.base_committed_at {
                facts.push(fact("Committed", ago(at), Named::Nothing));
            }
            facts.push(fact("Work branch", &w.branch, Named::Code));
            if w.merged_at.is_none() {
                facts.push(fact(
                    "Since then",
                    match w.base_moved {
                        0 => format!("{} has not moved", base_name(w)),
                        1 => format!("{} has 1 new commit", base_name(w)),
                        n => format!("{} has {n} new commits", base_name(w)),
                    },
                    Named::Nothing,
                ));
            }
        }
        Is::Merge => {
            facts.push(fact("Into", base_name(w), Named::Code));
            facts.push(fact("Commit", short(sha), Named::Code));
            if let Some(at) = w.merged_at {
                facts.push(fact("Merged", ago(at), Named::Nothing));
            }
            facts.push(fact(
                "Holds",
                count(all[at].ahead, "commit"),
                Named::Nothing,
            ));
        }
        Is::Working | Is::Commit | Is::Gone => {
            match row.made.as_ref().and_then(|m| m.agent.clone()) {
                Some(a) => facts.push(fact("Agent", a, Named::Agent)),
                None => {
                    if let Some(c) = commit {
                        facts.push(fact("Author", &c.author, Named::Nothing));
                    }
                }
            }
            if let Some(m) = &row.made {
                facts.push(fact("Stage", &m.name, Named::Nothing));
            }
            if let Some(c) = commit {
                facts.push(fact("Commit", short(&c.sha), Named::Code));
                let parents: Vec<&str> = c.parents.split(' ').map(short).collect();
                facts.push(fact(
                    if parents.len() > 1 {
                        "Parents"
                    } else {
                        "Parent"
                    },
                    parents.join(" "),
                    Named::Code,
                ));
            }
            facts.push(fact("Branch", &w.branch, Named::Code));
            if let Some(c) = commit {
                facts.push(fact("Committed", ago(c.committed_at), Named::Nothing));
            }
            if row.is == Is::Gone {
                facts.push(fact("Now", capital(&row.note), Named::Nothing));
            }
        }
    }
    Some(Side {
        title: row.title.clone(),
        place: all[at].name.clone(),
        is: row.is,
        sha: row.sha.clone(),
        branch: w.branch.clone(),
        facts,
        body: commit.map(|c| c.body.clone()).unwrap_or_default(),
        files: match (row.is, commit) {
            (Is::Working, _) => w.uncommitted.clone(),
            (_, Some(c)) => c.files.clone(),
            _ => Vec::new(),
        },
        made: row.made.clone(),
        workspace: w.id.clone(),
    })
}

/// `1 commit`, `3 commits`.
pub(crate) fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// What the tab shows: the branches, those listed, and the selected row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitTab {
    /// Every workspace's branch.
    pub(crate) all: Vec<Branch>,
    /// The workspace on show, or all of them.
    pub(crate) only: Option<usize>,
    /// The selected row.
    pub(crate) at: String,
    /// Its details.
    pub(crate) side: Option<Side>,
    /// The file whose lines show.
    pub(crate) file: usize,
}

impl GitTab {
    /// The branches listed.
    pub(crate) fn shown(&self) -> impl Iterator<Item = &Branch> {
        self.all
            .iter()
            .enumerate()
            .filter(|(i, _)| self.only.is_none_or(|o| o == *i))
            .map(|(_, b)| b)
    }

    fn keys(&self) -> Vec<&str> {
        self.shown()
            .flat_map(|b| &b.rows)
            .map(|r| r.key.as_str())
            .collect()
    }

    /// The lines to read from takod for what is selected.
    pub(crate) fn wants(&self) -> Option<CommitDiffParams> {
        let s = self.side.as_ref()?;
        let f = s.files.get(self.file)?;
        Some(CommitDiffParams {
            workspace: s.workspace.clone(),
            sha: s.sha.clone(),
            path: f.path.clone(),
        })
    }
}

/// The tab for `d` with `s` picked.
pub(crate) fn tab(d: &Detail, s: &GitState) -> GitTab {
    let all = branches(d);
    let mut t = GitTab {
        only: s.only.filter(|o| *o < all.len()),
        all,
        at: String::new(),
        side: None,
        file: 0,
    };
    let keys = t.keys();
    t.at = s
        .at
        .as_deref()
        .filter(|k| keys.contains(k))
        // What was uncommitted is most likely the newest commit now.
        .or_else(|| keys.first().copied())
        .unwrap_or_default()
        .to_owned();
    t.side = side(d, &t.all, &t.at);
    let files = t.side.as_ref().map_or(0, |s| s.files.len());
    t.file = s.file.min(files.saturating_sub(1));
    t
}

impl TakoApp {
    /// The Git tab, while it is on show and read.
    pub(crate) fn git_tab(&self) -> Option<GitTab> {
        let state = self.detail.as_ref().filter(|d| d.tab == Tab::Git)?;
        let Some(Ok(d)) = self.store.detail.as_ref() else {
            return None;
        };
        Some(tab(d, &state.git))
    }

    /// Changes what is picked, then reads the lines that show.
    pub(crate) fn git_pick(&mut self, pick: impl FnOnce(&mut GitState), cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            pick(&mut d.git);
        }
        self.git_ask(false);
        cx.notify();
    }

    /// Selects a row.
    pub(crate) fn git_show(&mut self, key: String, cx: &mut Context<Self>) {
        self.parts.panel.top();
        self.git_pick(
            |g| {
                g.at = Some(key);
                g.file = 0;
            },
            cx,
        );
    }

    /// Shows one workspace, or all.
    pub(crate) fn git_only(&mut self, only: Option<usize>, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_ref() {
            d.reveal.top();
        }
        self.parts.panel.top();
        self.git_pick(
            |g| {
                g.only = only;
                g.at = None;
                g.file = 0;
            },
            cx,
        );
    }

    /// Asks takod for the lines on show, unless they are there. `again` reads uncommitted ones
    /// once more: the agent may have gone on.
    pub(crate) fn git_ask(&mut self, again: bool) {
        let wants = self.git_tab().and_then(|t| t.wants());
        let Some(state) = self.detail.as_mut() else {
            return;
        };
        let Some(p) = wants.filter(|_| state.git.open) else {
            return;
        };
        let have = state.git.diff.as_ref().filter(|(have, _)| *have == p);
        if have.is_some() && !(again && p.sha.is_none()) {
            return;
        }
        // The old lines stay until the new ones are there, when they are the same file's.
        let old = have.and_then(|(_, lines)| lines.clone());
        state.git.diff = Some((p.clone(), old));
        if let Some(c) = &self.control {
            c.send(Request::CommitDiff(p));
        }
    }

    /// takod's answer to [`Self::git_ask`].
    pub(crate) fn git_answer(&mut self, p: &CommitDiffParams, got: Result<CommitDiff, String>) {
        if let Some((want, lines)) = self.detail.as_mut().and_then(|d| d.git.diff.as_mut())
            && want == p
        {
            *lines = Some(got.map(|d| self::lines(&d)));
        }
    }

    /// Goes to the stage that made the selected commit.
    pub(crate) fn git_stage(&mut self, cx: &mut Context<Self>) {
        let made = self.git_tab().and_then(|t| t.side).and_then(|s| s.made);
        if let Some(m) = made {
            let (run, node, attempt) = m.at;
            self.detail_show(Tab::Run, run, node, cx);
            self.detail_attempt_at(attempt, cx);
        }
    }

    /// Copies the selected commit's hash, or its branch's name.
    pub(crate) fn git_copy(&mut self, branch: bool, cx: &mut Context<Self>) {
        let Some(s) = self.git_tab().and_then(|t| t.side) else {
            return;
        };
        let text = if branch { Some(s.branch) } else { s.sha };
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            self.toast(format!("Copied {text}"), cx);
        }
    }

    /// A key on the Git tab; true when it was used.
    pub(super) fn git_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.git_tab() else {
            return false;
        };
        let shift = ks.modifiers.shift;
        if let Some(by) = list_step(ks) {
            let keys = t.keys();
            let last = keys.len().saturating_sub(1);
            let now = keys.iter().position(|k| *k == t.at).unwrap_or(0);
            let to = match by {
                FIRST => 0,
                LAST => last,
                by => now.saturating_add_signed(by).min(last),
            };
            if let Some(d) = self.detail.as_ref() {
                d.reveal.follow(if to == 0 { FIRST } else { by });
            }
            if let Some(key) = keys.get(to).map(|k| (*k).to_owned()) {
                self.git_show(key, cx);
            }
            return true;
        }
        let files = t.side.as_ref().map_or(0, |s| s.files.len());
        match (ks.key.as_str(), shift) {
            ("j" | "k", true) if files > 1 => {
                let by = if ks.key == "j" { 1 } else { -1 };
                let to = t.file.saturating_add_signed(by).min(files - 1);
                self.parts.panel.follow(by);
                self.git_pick(
                    |g| {
                        g.file = to;
                        g.open = true;
                    },
                    cx,
                );
            }
            ("l" | "right" | "h" | "left", false) => {
                // All, then each workspace.
                let n = t.all.len() + 1;
                let now = t.only.map_or(0, |o| o + 1);
                let by = if matches!(ks.key.as_str(), "l" | "right") {
                    1
                } else {
                    n - 1
                };
                self.git_only(((now + by) % n).checked_sub(1), cx);
            }
            ("enter", false) => self.git_pick(|g| g.open = !g.open, cx),
            ("y", shift) => self.git_copy(shift, cx),
            ("g", false) if t.side.as_ref().is_some_and(|s| s.made.is_some()) => {
                self.git_stage(cx);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use tako_proto::detail::{DetailRun, DetailStage, DetailTrack};

    use super::*;

    const M: i64 = 60_000;

    fn file(path: &str, added: u32, removed: u32) -> DetailFile {
        DetailFile {
            path: path.into(),
            kind: "modified".into(),
            added: Some(added),
            removed: Some(removed),
        }
    }

    fn commit(sha: &str, subject: &str, stage: Option<&str>) -> DetailCommit {
        DetailCommit {
            id: sha.into(),
            sha: sha.into(),
            parents: "aaaaaaaaaa".into(),
            subject: subject.into(),
            author: "Someone".into(),
            committed_at: 50 * M,
            stage: stage.map(Into::into),
            files: vec![file("a.rs", 3, 1), file("b.rs", 2, 0)],
            ..DetailCommit::default()
        }
    }

    fn sample() -> Detail {
        let attempt = |id: &str, status: &str| DetailAttempt {
            id: id.into(),
            stage_key: "fix".into(),
            agent: Some("Vega".into()),
            status: status.into(),
            ..DetailAttempt::default()
        };
        let mut gone = commit("cccccccccc", "One", None);
        gone.dropped_at = Some(55 * M);
        gone.replaced_by = Some("bbbbbbbbbb".into());
        Detail {
            now: 60 * M,
            workspaces: vec![
                DetailWorkspace {
                    id: "TW1".into(),
                    code: "be".into(),
                    name: "Backend".into(),
                    branch: "tako/x".into(),
                    base_commit: "aaaaaaaaaa".into(),
                    base_branch: Some("main".into()),
                    base_subject: Some("Before".into()),
                    base_author: Some("Maya".into()),
                    base_committed_at: Some(0),
                    base_moved: 3,
                    commits: vec![commit("bbbbbbbbbb", "One", Some("A1")), gone],
                    uncommitted: vec![file("a.rs", 12, 4)],
                    ..DetailWorkspace::default()
                },
                DetailWorkspace {
                    id: "TW2".into(),
                    code: "fe".into(),
                    name: "Frontend".into(),
                    base_commit: "dddddddddd".into(),
                    commits: vec![commit("eeeeeeeeee", "By hand", None)],
                    merged_at: Some(59 * M),
                    merge_commit: Some("ffffffffff".into()),
                    base_moved: 1,
                    ..DetailWorkspace::default()
                },
            ],
            runs: vec![DetailRun {
                tracks: vec![DetailTrack {
                    workspace: "be".into(),
                    stages: vec![DetailStage {
                        key: "fix".into(),
                        name: "Fix".into(),
                        ..DetailStage::default()
                    }],
                    attempts: vec![attempt("A1", "passed"), attempt("A2", "running")],
                    ..DetailTrack::default()
                }],
                ..DetailRun::default()
            }],
            ..Detail::default()
        }
    }

    #[test]
    fn a_branch_lists_its_work_down_to_its_base() {
        let b = branches(&sample());
        let kinds: Vec<Is> = b[0].rows.iter().map(|r| r.is).collect();
        assert_eq!(kinds, [Is::Working, Is::Commit, Is::Gone, Is::Base]);
        assert_eq!((b[0].ahead, b[0].moved), (1, 3));
        assert_eq!(b[0].lines, (17, 5), "the one that is gone doesn't count");
        let rows = &b[0].rows;
        assert_eq!(rows[0].made.as_ref().unwrap().name, "Fix, attempt 2");
        assert_eq!(rows[1].made.as_ref().unwrap().at, (0, 0, 0));
        assert_eq!(rows[1].who, "Vega");
        assert_eq!(rows[2].note, "replaced by bbbbbbbb");
        assert_eq!(rows[3].who, "Started from main");
        // Merged: how far main moved says nothing any more.
        let kinds: Vec<Is> = b[1].rows.iter().map(|r| r.is).collect();
        assert_eq!(kinds, [Is::Merge, Is::Commit, Is::Base]);
        assert_eq!((b[1].moved, b[1].merged), (0, true));
        assert_eq!(b[1].rows[1].who, "Someone", "no stage: git's author");
    }

    #[test]
    fn the_side_follows_the_selection() {
        let d = sample();
        let mut s = GitState::default();
        let t = tab(&d, &s);
        assert_eq!(t.at, "be:working");
        let wants = t.wants().unwrap();
        assert_eq!((wants.sha, wants.path.as_str()), (None, "a.rs"));
        s.at = Some("be:bbbbbbbbbb".into());
        s.file = 9;
        let t = tab(&d, &s);
        assert_eq!(t.file, 1);
        let wants = t.wants().unwrap();
        assert_eq!(
            (wants.workspace.as_str(), wants.path.as_str()),
            ("TW1", "b.rs")
        );
        let facts = t.side.unwrap().facts;
        let labels: Vec<_> = facts.iter().map(|f| f.label).collect();
        assert_eq!(
            labels,
            ["Agent", "Stage", "Commit", "Parent", "Branch", "Committed"]
        );
        // The base has no files of the task's, and says how far main went.
        s.at = Some("be:base".into());
        let t = tab(&d, &s);
        assert!(t.wants().is_none());
        assert_eq!(
            t.side.unwrap().facts.last().unwrap().value,
            "main has 3 new commits"
        );
        // One workspace: a row of another one can't be selected.
        s.only = Some(1);
        assert_eq!(tab(&d, &s).at, "fe:merge");
    }

    #[test]
    fn a_diff_reads_as_lines_with_signs() {
        let got = lines(&CommitDiff {
            diff: "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +7,3 @@ fn x() {\n a\n-b\n+c\n\\ No newline at end of file\n"
                .into(),
            cut: false,
        });
        let want: Vec<(char, String)> = [
            ('@', "line 7  fn x() {"),
            (' ', "a"),
            ('-', "b"),
            ('+', "c"),
        ]
        .map(|(c, s)| (c, s.to_owned()))
        .into();
        assert_eq!((got.lines, got.note), (want, None));
        let binary = CommitDiff {
            diff: "Binary files a/x and b/x differ\n".into(),
            cut: false,
        };
        assert_eq!(lines(&binary).note, Some("A binary file."));
        assert!(lines(&CommitDiff::default()).note.is_some());
    }
}
