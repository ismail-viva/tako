//! Watch mode's view model (step 7.8): what a session's transcript entries look like on screen,
//! and which `transcript.query` the filters ask takod for. Pure, so it is tested without a
//! window.
//!
//! Entries come from 3.4's parsers through `transcript_entry`, so a finished session reads the
//! same after its worktree is gone. The plan's kinds are groups of the stored kinds: a message
//! (prompts, replies, thinking, agent messages, summaries), a tool call, an edit (a tool call
//! that writes a file), a command (a shell tool call) and a result (tool results, errors and
//! permission prompts).

use tako_proto::transcript::{Item, QueryParams};

/// Entries asked for per query: takod's most.
pub(crate) const LIMIT: u32 = 1000;

/// What the screen shows of each kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum View {
    /// Prompts, replies and summaries only.
    Minimal,
    /// Every entry.
    #[default]
    Everything,
}

/// A kind of entry, as the plan groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Group {
    /// Prompts, replies, thinking, agent messages, summaries and system lines.
    Message,
    /// A tool call that is neither an edit nor a command (a read, a search).
    ToolCall,
    /// A tool call that writes a file.
    Edit,
    /// A shell command.
    Command,
    /// Tool results, errors and permission prompts.
    Result,
}

impl Group {
    /// Every group, in the order `f` cycles them.
    pub(crate) const ALL: [Self; 5] = [
        Self::Message,
        Self::ToolCall,
        Self::Edit,
        Self::Command,
        Self::Result,
    ];

    /// The chip's label.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Message => "Messages",
            Self::ToolCall => "Tool calls",
            Self::Edit => "Edits",
            Self::Command => "Commands",
            Self::Result => "Results",
        }
    }

    /// The stored kinds takod is asked for.
    fn kinds(self) -> &'static [&'static str] {
        match self {
            Self::Message => &[
                "user_input",
                "assistant_text",
                "thinking",
                "message_in",
                "message_out",
                "summary",
                "system",
            ],
            Self::ToolCall | Self::Edit | Self::Command => &["tool_call"],
            Self::Result => &["tool_result", "error", "permission"],
        }
    }
}

/// Tools that change a file, across the CLIs' names.
const EDIT_TOOLS: &[&str] = &[
    "edit",
    "multiedit",
    "write",
    "notebookedit",
    "apply_patch",
    "str_replace",
    "str_replace_editor",
    "create_file",
    "write_file",
    "replace",
];
/// Tools that run a shell command.
const COMMAND_TOOLS: &[&str] = &[
    "bash",
    "shell",
    "exec_command",
    "run_shell_command",
    "local_shell",
    "terminal",
];

/// Whether `tool` runs shell commands.
#[must_use]
pub(crate) fn is_command(tool: &str) -> bool {
    COMMAND_TOOLS.contains(&tool.to_ascii_lowercase().as_str())
}

/// The group of one entry.
#[must_use]
pub(crate) fn group(kind: &str, tool: Option<&str>) -> Group {
    match kind {
        "tool_call" => {
            let tool = tool.unwrap_or_default().to_ascii_lowercase();
            if EDIT_TOOLS.contains(&tool.as_str()) {
                Group::Edit
            } else if is_command(&tool) {
                Group::Command
            } else {
                Group::ToolCall
            }
        }
        "tool_result" | "error" | "permission" => Group::Result,
        _ => Group::Message,
    }
}

/// The label of a stored kind, as the design's KINDS list.
#[must_use]
pub(crate) fn kind_label(kind: &str, tool: Option<&str>) -> &'static str {
    match kind {
        "user_input" => "Prompt",
        "assistant_text" => "Reply",
        "thinking" => "Thinking",
        "tool_call" => match group(kind, tool) {
            Group::Edit => "Edit",
            Group::Command => "Command",
            _ => "Tool call",
        },
        "tool_result" => "Tool result",
        "message_in" => "Message in",
        "message_out" => "Message out",
        "permission" => "Permission",
        "error" => "Error",
        "summary" => "Summary",
        _ => "System",
    }
}

/// The screen's filters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// Minimal or everything (m).
    pub(crate) view: View,
    /// One kind only (f cycles), or every kind.
    pub(crate) group: Option<Group>,
    /// One tool only (t cycles).
    pub(crate) tool: Option<String>,
    /// One file only (p cycles); takod matches it as a prefix.
    pub(crate) path: Option<String>,
    /// The search box's text.
    pub(crate) search: String,
    /// Only what failed (e).
    pub(crate) failed: bool,
}

impl Filters {
    /// The next kind filter: every kind, then each group, then every kind again. A kind
    /// filter shows everything, so it also leaves the minimal view.
    pub(crate) fn cycle_group(&mut self) {
        self.set_group(match self.group {
            None => Some(Group::ALL[0]),
            Some(g) => Group::ALL
                .iter()
                .position(|x| *x == g)
                .and_then(|i| Group::ALL.get(i + 1).copied()),
        });
    }

    /// One kind only, or every kind.
    pub(crate) fn set_group(&mut self, group: Option<Group>) {
        self.group = group;
        self.failed = false;
        if self.group.is_some() {
            self.view = View::Everything;
        }
    }

    /// The query for `session`'s entries that match the filters takod can apply. Edits,
    /// commands and other tool calls are all `tool_call` to takod; [`rows`] tells them apart.
    #[must_use]
    pub(crate) fn params(&self, session: &str) -> QueryParams {
        let kinds: Vec<String> = match (self.group, self.view) {
            (Some(g), _) => g.kinds().iter().map(|k| (*k).to_owned()).collect(),
            // The minimal view counts what it folds away, so it reads every kind too.
            (None, _) => Vec::new(),
        };
        QueryParams {
            session: Some(session.to_owned()),
            kinds,
            tool: self.tool.clone(),
            path: self.path.clone(),
            search: fts(&self.search),
            limit: Some(LIMIT),
            bodies: true,
            ..QueryParams::default()
        }
    }

    /// Whether any filter is set.
    #[must_use]
    pub(crate) fn any(&self) -> bool {
        self.group.is_some()
            || self.tool.is_some()
            || self.path.is_some()
            || !self.search.trim().is_empty()
            || self.failed
    }
}

/// The FTS5 query for typed text: each word as a quoted prefix, so `cook rac` finds
/// "cookie race" and quotes or operators typed in it are plain text.
#[must_use]
pub(crate) fn fts(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// How an entry is drawn: each has its own style in the flow (`super::flow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Look {
    /// What the agent was asked.
    Prompt,
    /// The agent's words.
    Reply,
    /// A stored summary, or the reply that closes a turn.
    Summary,
    /// The agent's reasoning.
    Thinking,
    /// A read, a search or another tool.
    Tool,
    /// A tool call that writes a file.
    Edit,
    /// A shell command.
    Command,
    /// What a tool gave back.
    Output,
    /// A failed tool, or an error of the CLI.
    Error,
    /// Between agents.
    Message,
    /// A permission prompt.
    Permission,
    /// The CLI's own lines.
    System,
    /// The work between two messages, folded into one line (the minimal view).
    Strip,
    /// A skill, a slash command or a connected server's tool: one small chip.
    Chip,
}

impl Look {
    fn of(kind: &str, tool: Option<&str>, summary: &str) -> Self {
        match kind {
            "user_input" if summary.trim_start().starts_with('/') && !summary.contains('\n') => {
                Self::Chip
            }
            "user_input" => Self::Prompt,
            "assistant_text" => Self::Reply,
            "summary" => Self::Summary,
            "thinking" => Self::Thinking,
            "tool_call" => match group(kind, tool) {
                Group::Edit => Self::Edit,
                Group::Command => Self::Command,
                _ if chip(tool.unwrap_or_default()).is_some() => Self::Chip,
                _ => Self::Tool,
            },
            // The parsers start a failed result's summary with "error".
            "tool_result" if starts_with_error(summary) => Self::Error,
            "tool_result" => Self::Output,
            "error" => Self::Error,
            "message_in" | "message_out" => Self::Message,
            "permission" => Self::Permission,
            _ => Self::System,
        }
    }
}

/// The chip of a tool that is a skill or a connected (MCP) server's: its kind and its name.
#[must_use]
pub(crate) fn chip(tool: &str) -> Option<(&'static str, String)> {
    if tool.eq_ignore_ascii_case("skill") {
        return Some(("Skill", String::new()));
    }
    let rest = tool.strip_prefix("mcp__")?;
    let (server, name) = rest.split_once("__").unwrap_or((rest, ""));
    Some(("MCP", format!("{server} {name}").trim().to_owned()))
}

fn starts_with_error(s: &str) -> bool {
    s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("error"))
}

/// One entry on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// The entry's id.
    pub(crate) id: String,
    /// Time since the first entry shown (`+3:07`).
    pub(crate) time: String,
    /// Its kind's label.
    pub(crate) kind: &'static str,
    /// How it is drawn.
    pub(crate) look: Look,
    /// One line.
    pub(crate) summary: String,
    /// The tool it called or came from.
    pub(crate) tool: String,
    /// The file it touched (o opens it).
    pub(crate) file: Option<String>,
    /// The full content, when it says more than the summary.
    pub(crate) body: Option<String>,
    /// The agent's first entry after a prompt: its name goes above.
    pub(crate) lead: bool,
    /// The output of the call right above it, drawn as one piece with it.
    pub(crate) joined: bool,
    /// The last reply after some work, so a summary once the agent has stopped.
    pub(crate) last_word: bool,
    /// A prompt's number among the prompts shown, from 1.
    pub(crate) turn: usize,
    /// A call's answer: it worked, or it failed. None while it runs (or the answer isn't shown).
    pub(crate) ok: Option<bool>,
    /// How long a call took, once it answered (`12.4s`).
    pub(crate) took: String,
    /// A strip's failed calls.
    pub(crate) fails: usize,
}

impl Row {
    /// All it says.
    #[must_use]
    pub(crate) fn text(&self) -> &str {
        self.body.as_deref().unwrap_or(&self.summary)
    }

    /// What a tool call works on: its summary without the tool's name.
    #[must_use]
    pub(crate) fn detail(&self) -> &str {
        self.summary
            .strip_prefix(self.tool.as_str())
            .map_or(self.summary.as_str(), |s| s.trim_start_matches(':').trim())
    }
}

/// The rows for `entries` (oldest first) under `filters`, every strip folded.
#[cfg(test)]
#[must_use]
pub(crate) fn rows(entries: &[Item], filters: &Filters) -> Vec<Row> {
    rows_with(entries, filters, &std::collections::HashSet::new())
}

/// The rows for `entries` (oldest first) under `filters`. In the minimal view the work between
/// two messages is one strip; a strip whose id is in `open` is followed by what it folds.
#[must_use]
pub(crate) fn rows_with(
    entries: &[Item],
    filters: &Filters,
    open: &std::collections::HashSet<String>,
) -> Vec<Row> {
    let start = entries.iter().map(|e| e.ts).find(|ts| *ts > 0).unwrap_or(0);
    let mut times: Vec<i64> = Vec::new();
    let mut rows: Vec<Row> = entries
        .iter()
        .filter_map(|e| {
            let tool = e.tool_name.as_deref();
            if filters
                .group
                .is_some_and(|want| want != group(&e.kind, tool))
            {
                return None;
            }
            let body = e
                .body
                .as_ref()
                .filter(|b| b.trim() != e.summary.trim())
                .cloned();
            times.push(e.ts);
            Some(Row {
                id: e.id.clone(),
                time: elapsed(start, e.ts),
                kind: kind_label(&e.kind, tool),
                look: Look::of(&e.kind, tool, &e.summary),
                summary: e.summary.clone(),
                tool: e.tool_name.clone().unwrap_or_default(),
                file: e.file_path.clone(),
                body,
                lead: false,
                joined: false,
                last_word: false,
                turn: 0,
                ok: None,
                took: String::new(),
                fails: 0,
            })
        })
        .collect();
    // A search or a tool or file filter leaves gaps, so what ends a turn isn't known.
    let whole = filters.tool.is_none() && filters.path.is_none() && filters.search.is_empty();
    link(&mut rows, whole);
    answer(&mut rows, &times);
    if filters.failed {
        let keep: Vec<bool> = (0..rows.len())
            .map(|i| {
                rows[i].look == Look::Error
                    || (rows[i].ok == Some(false) && rows.get(i + 1).is_some_and(|n| n.joined))
            })
            .collect();
        let mut keep = keep.into_iter();
        rows.retain(|_| keep.next().unwrap_or(false));
    } else if filters.view == View::Minimal && filters.group.is_none() {
        rows = fold(rows, open);
    }
    name(&mut rows);
    rows
}

/// Whether the minimal view shows a row as it is.
fn minimal(look: Look) -> bool {
    matches!(
        look,
        Look::Prompt | Look::Reply | Look::Summary | Look::Permission
    )
}

/// The id of the strip that starts at the entry `first`.
#[must_use]
pub(crate) fn strip_id(first: &str) -> String {
    format!("strip:{first}")
}

/// Folds each run of work between messages into a strip; an open strip keeps its rows after it.
fn fold(rows: Vec<Row>, open: &std::collections::HashSet<String>) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    let mut run: Vec<Row> = Vec::new();
    let close = |out: &mut Vec<Row>, run: &mut Vec<Row>| {
        let Some(first) = run.first() else {
            return;
        };
        let id = strip_id(&first.id);
        let shown = open.contains(&id);
        out.push(Row {
            id,
            time: first.time.clone(),
            kind: "Work",
            look: Look::Strip,
            summary: strip_line(run),
            tool: String::new(),
            file: None,
            body: None,
            lead: false,
            joined: false,
            last_word: false,
            turn: 0,
            ok: None,
            took: String::new(),
            fails: run.iter().filter(|r| r.look == Look::Error).count(),
        });
        if shown {
            out.append(run);
        } else {
            run.clear();
        }
    };
    for r in rows {
        if minimal(r.look) {
            close(&mut out, &mut run);
            out.push(r);
        } else {
            run.push(r);
        }
    }
    close(&mut out, &mut run);
    out
}

/// What a strip says it folds: `12 tool calls · 3 edits · 2 commands`.
fn strip_line(run: &[Row]) -> String {
    let count = |f: fn(&Row) -> bool| run.iter().filter(|r| f(r)).count();
    let parts = [
        // A chip with no tool is a slash command the user typed.
        (
            count(|r| r.look == Look::Tool || (r.look == Look::Chip && !r.tool.is_empty())),
            "tool call",
        ),
        (count(|r| r.look == Look::Edit), "edit"),
        (count(|r| r.look == Look::Command), "command"),
        (
            count(|r| r.look == Look::Chip && r.tool.is_empty()),
            "slash command",
        ),
        (count(|r| r.look == Look::Message), "message"),
        (count(|r| r.look == Look::Thinking), "thought"),
    ];
    let said: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}{}", if *n == 1 { "" } else { "s" }))
        .collect();
    if said.is_empty() {
        let n = run.len();
        format!("{n} {}", if n == 1 { "entry" } else { "entries" })
    } else {
        said.join(" · ")
    }
}

/// Tells each call how its answer went and how long it took.
fn answer(rows: &mut [Row], times: &[i64]) {
    for i in 1..rows.len() {
        if !rows[i].joined {
            continue;
        }
        let ok = rows[i].look != Look::Error;
        let ms = times
            .get(i)
            .zip(times.get(i - 1))
            .map_or(0, |(end, start)| (end - start).max(0));
        rows[i - 1].ok = Some(ok);
        rows[i - 1].took = took(ms);
    }
}

/// `0.3s`, `12.4s`, `2m 05s`.
#[must_use]
pub(crate) fn took(ms: i64) -> String {
    match ms {
        0 => String::new(),
        ms if ms < 60_000 => format!("{}.{}s", ms / 1000, ms % 1000 / 100),
        ms => format!("{}m {:02}s", ms / 60_000, ms / 1000 % 60),
    }
}

/// Numbers the prompts and marks the agent's first row after each.
fn name(rows: &mut [Row]) {
    let (mut named, mut turn) = (false, 0);
    for r in rows {
        r.lead = false;
        match r.look {
            Look::Prompt => {
                turn += 1;
                r.turn = turn;
                named = false;
            }
            Look::System | Look::Message => {}
            // A slash command is yours, not the agent's.
            Look::Chip if r.tool.is_empty() => {}
            _ => {
                r.lead = !named;
                named = true;
            }
        }
    }
}

/// How many entries there are of each kind the chips show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Prompts, replies and the rest of the words.
    pub(crate) messages: usize,
    /// Reads, searches and other tools.
    pub(crate) tools: usize,
    /// Edits.
    pub(crate) edits: usize,
    /// Shell commands.
    pub(crate) commands: usize,
    /// Failed calls and the CLI's errors.
    pub(crate) errors: usize,
}

impl Counts {
    /// The counts of `entries`.
    #[must_use]
    pub(crate) fn of(entries: &[Item]) -> Self {
        let mut c = Self::default();
        for e in entries {
            let tool = e.tool_name.as_deref();
            match group(&e.kind, tool) {
                Group::Message => c.messages += 1,
                Group::ToolCall => c.tools += 1,
                Group::Edit => c.edits += 1,
                Group::Command => c.commands += 1,
                Group::Result => {
                    c.errors += usize::from(Look::of(&e.kind, tool, &e.summary) == Look::Error);
                }
            }
        }
        c
    }

    /// The count a group's chip shows.
    #[must_use]
    pub(crate) fn get(self, group: Group) -> usize {
        match group {
            Group::Message => self.messages,
            Group::ToolCall => self.tools,
            Group::Edit => self.edits,
            Group::Command => self.commands,
            Group::Result => self.errors,
        }
    }
}

/// Marks what a row is to its neighbours: the agent's first after a prompt, a call's output,
/// and (when every entry is there) the reply that closes a turn.
fn link(rows: &mut [Row], whole: bool) {
    // The turn's latest reply, while nothing but the CLI's lines came after it.
    let mut reply: Option<usize> = None;
    let mut worked = false;
    for i in 0..rows.len() {
        let look = rows[i].look;
        rows[i].joined = i > 0
            && matches!(look, Look::Output | Look::Error)
            && matches!(
                rows[i - 1].look,
                Look::Tool | Look::Edit | Look::Command | Look::Chip
            )
            && !rows[i].tool.is_empty()
            && rows[i].tool == rows[i - 1].tool;
        match look {
            Look::Prompt => {
                if let Some(r) = reply.take() {
                    rows[r].last_word = whole;
                }
                worked = false;
            }
            Look::Reply => {
                reply = worked.then_some(i);
                worked = true;
            }
            Look::System => {}
            _ => {
                reply = None;
                worked = true;
            }
        }
    }
    if let Some(r) = reply {
        rows[r].last_word = whole;
    }
}

/// How the list's rows change from `old` to `new`: how many leave the front (the newest 1,000
/// move on), and how many then stay as they are. Everything after those is new.
#[must_use]
pub(crate) fn kept(old: &[Row], new: &[Row]) -> (usize, usize) {
    let gone = new
        .first()
        .and_then(|f| old.iter().position(|o| o.id == f.id))
        .unwrap_or(old.len());
    let same = old[gone..]
        .iter()
        .zip(new)
        .take_while(|(a, b)| a.id == b.id)
        .count();
    (gone, same)
}

/// The row j or k selects. The page scrolls under a reading line; the selection closes in on
/// the row at that line (`at`), keeps to the rows in view (`seen`), and walks on by itself
/// once the page can't scroll further.
#[must_use]
pub(crate) fn step(
    sel: usize,
    down: bool,
    scrolls: bool,
    at: usize,
    seen: (usize, usize),
) -> usize {
    let next = match (scrolls, down) {
        (false, true) => sel + 1,
        (false, false) => sel.saturating_sub(1),
        (true, true) => sel + at.saturating_sub(sel).div_ceil(2),
        (true, false) => sel - sel.saturating_sub(at).div_ceil(2),
    };
    next.clamp(seen.0, seen.1.max(seen.0))
}

/// `+m:ss` (or `+h:mm:ss`) from `start` to `at`.
fn elapsed(start: i64, at: i64) -> String {
    let s = (at - start).max(0) / 1000;
    if s >= 3600 {
        format!("+{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("+{}:{:02}", s / 60, s % 60)
    }
}

/// The distinct values of one field, sorted, for t and p to cycle through.
#[must_use]
pub(crate) fn options<'a>(entries: impl Iterator<Item = &'a Option<String>>) -> Vec<String> {
    let mut out: Vec<String> = entries.flatten().cloned().collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The next of `options` after `current`, then none (every value).
#[must_use]
pub(crate) fn next_option(options: &[String], current: Option<&str>) -> Option<String> {
    match current {
        None => options.first().cloned(),
        Some(c) => options
            .iter()
            .position(|o| o == c)
            .and_then(|i| options.get(i + 1))
            .cloned(),
    }
}

/// The count line (`42 entries`, `3 of 42 entries match`).
#[must_use]
pub(crate) fn count_line(shown: usize, loaded: usize, filtered: bool) -> String {
    let more = if loaded >= LIMIT as usize {
        " (the newest 1,000)"
    } else {
        ""
    };
    if filtered {
        format!("{shown} matching entries{more}")
    } else {
        format!("{shown} entries{more}")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn item(seq: u32, kind: &str, summary: &str) -> Item {
        Item {
            id: format!("e{seq}"),
            session: "s1".into(),
            seq,
            ts: 1_000_000 + i64::from(seq) * 61_000,
            kind: kind.into(),
            summary: summary.into(),
            body: None,
            tool_name: None,
            file_path: None,
            tokens: None,
        }
    }

    fn tool(seq: u32, name: &str, file: Option<&str>) -> Item {
        Item {
            tool_name: Some(name.into()),
            file_path: file.map(Into::into),
            ..item(seq, "tool_call", name)
        }
    }

    pub(crate) fn sample() -> Vec<Item> {
        vec![
            item(0, "user_input", "Add the CSV export"),
            item(1, "thinking", "Where does the export go?"),
            tool(2, "Read", Some("src/export.rs")),
            Item {
                body: Some("fn export() {}\n".repeat(20)),
                ..tool(3, "Edit", Some("src/export.rs"))
            },
            tool(4, "Bash", None),
            item(5, "tool_result", "ok: 12 passed"),
            item(6, "assistant_text", "Done: the export writes CSV."),
            item(7, "summary", "Built the CSV export"),
        ]
    }

    #[test]
    fn every_kind_has_its_label_and_group() {
        let r = rows(&sample(), &Filters::default());
        let kinds: Vec<_> = r.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [
                "Prompt",
                "Thinking",
                "Tool call",
                "Edit",
                "Command",
                "Tool result",
                "Reply",
                "Summary"
            ]
        );
        let looks: Vec<_> = r.iter().map(|r| r.look).collect();
        assert_eq!(
            looks,
            [
                Look::Prompt,
                Look::Thinking,
                Look::Tool,
                Look::Edit,
                Look::Command,
                Look::Output,
                Look::Reply,
                Look::Summary
            ],
            "every kind has its own style"
        );
        assert_eq!(r[2].file.as_deref(), Some("src/export.rs"));
        assert_eq!(r[4].tool, "Bash");
        assert_eq!(r[0].time, "+0:00");
        assert_eq!(r[7].time, "+7:07");
        // A body only when it says more than the summary.
        assert!(r[3].body.is_some() && r[0].body.is_none());
        assert_eq!(group("tool_call", Some("apply_patch")), Group::Edit);
        assert_eq!(group("tool_call", Some("exec_command")), Group::Command);
        assert_eq!(group("error", None), Group::Result);
        assert_eq!(group("message_in", None), Group::Message);
    }

    fn looks_of(entries: &[Item]) -> Vec<Row> {
        rows(entries, &Filters::default())
    }

    #[test]
    fn a_turns_last_reply_after_work_is_its_summary() {
        let entries = [
            item(0, "user_input", "Add it"),
            item(1, "assistant_text", "Looking."),
            tool(2, "Bash", None),
            item(3, "assistant_text", "Added."),
            item(4, "system", "turn took 9s"),
            item(5, "user_input", "Thanks"),
            item(6, "assistant_text", "You're welcome."),
        ];
        let last: Vec<_> = looks_of(&entries).iter().map(|r| r.last_word).collect();
        assert_eq!(last, [false, false, false, true, false, false, false]);
        let lead: Vec<_> = looks_of(&entries).iter().map(|r| r.lead).collect();
        assert_eq!(lead, [false, true, false, false, false, false, true]);
        // A search shows only some entries, so nothing is known to close a turn.
        let f = Filters {
            search: "added".into(),
            ..Filters::default()
        };
        assert!(rows(&entries, &f).iter().all(|r| !r.last_word));
    }

    #[test]
    fn an_output_joins_the_call_right_above_it() {
        let out = |seq, name: &str, text: &str| Item {
            tool_name: Some(name.into()),
            ..item(seq, "tool_result", text)
        };
        let r = looks_of(&[
            tool(0, "Bash", None),
            out(1, "Bash", "ok"),
            tool(2, "Read", None),
            out(3, "Bash", "error: exit 1"),
        ]);
        let joined: Vec<_> = r.iter().map(|r| r.joined).collect();
        assert_eq!(joined, [false, true, false, false]);
        assert_eq!(r[3].look, Look::Error);
    }

    #[test]
    fn new_entries_keep_the_rows_already_listed() {
        let e: Vec<Item> = (0..6).map(|i| item(i, "assistant_text", "x")).collect();
        let r = |range: std::ops::Range<usize>| looks_of(&e[range]);
        assert_eq!(kept(&r(0..4), &r(0..6)), (0, 4));
        assert_eq!(kept(&r(0..4), &r(2..6)), (2, 2), "the oldest left");
        assert_eq!(kept(&r(0..2), &r(3..6)), (2, 0));
        assert_eq!(kept(&[], &r(0..2)), (0, 0));
        assert_eq!(kept(&r(0..2), &[]), (2, 0));
    }

    #[test]
    fn the_selection_follows_the_page() {
        // The page scrolls: it closes in on the row at the reading line.
        assert_eq!(step(2, true, true, 6, (1, 9)), 4);
        assert_eq!(step(5, true, true, 6, (1, 9)), 6);
        assert_eq!(step(6, true, true, 6, (1, 9)), 6);
        assert_eq!(step(8, true, true, 6, (1, 9)), 8, "never backwards");
        assert_eq!(step(9, false, true, 6, (1, 9)), 7);
        // Scrolled out of view by the wheel: back to what shows.
        assert_eq!(step(0, true, true, 40, (38, 45)), 38);
        // The end of the page: on to the last row, and no further.
        assert_eq!(step(8, true, false, 6, (1, 9)), 9);
        assert_eq!(step(9, true, false, 6, (1, 9)), 9);
        assert_eq!(step(0, false, false, 0, (0, 9)), 0);
    }

    #[test]
    fn minimal_keeps_prompts_replies_and_summaries_and_folds_the_work() {
        let f = Filters {
            view: View::Minimal,
            ..Filters::default()
        };
        let r = rows(&sample(), &f);
        assert_eq!(
            r.iter().map(|r| r.kind).collect::<Vec<_>>(),
            ["Prompt", "Work", "Reply", "Summary"]
        );
        // The work between them is one strip that says what it folds; opened, its rows follow.
        let strip = &r[1];
        assert_eq!(strip.look, Look::Strip);
        assert!(strip.summary.contains("tool call"), "{}", strip.summary);
        let open = std::collections::HashSet::from([strip.id.clone()]);
        assert!(rows_with(&sample(), &f, &open).len() > r.len());
        // Every kind is asked for: the strips are counted here.
        assert!(f.params("s1").kinds.is_empty());
    }

    #[test]
    fn kind_filters_cycle_and_ask_takod_for_their_kinds() {
        let mut f = Filters {
            view: View::Minimal,
            ..Filters::default()
        };
        let mut seen = Vec::new();
        for _ in 0..6 {
            f.cycle_group();
            seen.push(f.group);
        }
        assert_eq!(
            seen,
            [
                Some(Group::Message),
                Some(Group::ToolCall),
                Some(Group::Edit),
                Some(Group::Command),
                Some(Group::Result),
                None
            ]
        );
        assert_eq!(f.view, View::Everything, "a kind filter shows everything");
        f.group = Some(Group::Edit);
        assert_eq!(f.params("s1").kinds, ["tool_call"]);
        let r = rows(&sample(), &f);
        assert_eq!(r.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["e3"]);
        f.group = Some(Group::Command);
        assert_eq!(rows(&sample(), &f)[0].id, "e4");
        f.group = Some(Group::Result);
        assert_eq!(f.params("s1").kinds, ["tool_result", "error", "permission"]);
    }

    #[test]
    fn tool_path_and_search_go_to_takod() {
        let f = Filters {
            tool: Some("Edit".into()),
            path: Some("src/export.rs".into()),
            search: "cook \"rac".into(),
            ..Filters::default()
        };
        let p = f.params("s1");
        assert_eq!(p.session.as_deref(), Some("s1"));
        assert_eq!(p.tool.as_deref(), Some("Edit"));
        assert_eq!(p.path.as_deref(), Some("src/export.rs"));
        assert_eq!(p.search.as_deref(), Some("\"cook\"* \"\"\"rac\"*"));
        assert_eq!(p.limit, Some(LIMIT));
        assert!(p.bodies && p.kinds.is_empty());
        assert!(f.any() && !Filters::default().any());
        assert_eq!(fts("   "), None);
    }

    #[test]
    fn tools_and_paths_cycle_then_clear() {
        let s = sample();
        let tools = options(s.iter().map(|e| &e.tool_name));
        assert_eq!(tools, ["Bash", "Edit", "Read"]);
        let paths = options(s.iter().map(|e| &e.file_path));
        assert_eq!(paths, ["src/export.rs"]);
        assert_eq!(next_option(&tools, None).as_deref(), Some("Bash"));
        assert_eq!(next_option(&tools, Some("Bash")).as_deref(), Some("Edit"));
        assert_eq!(next_option(&tools, Some("Read")), None);
        assert_eq!(next_option(&[], None), None);
    }

    #[test]
    fn counts_and_times() {
        assert_eq!(count_line(8, 8, false), "8 entries");
        assert_eq!(count_line(3, 8, true), "3 matching entries");
        assert_eq!(
            count_line(1000, 1000, false),
            "1000 entries (the newest 1,000)"
        );
        assert_eq!(elapsed(0, 3_723_000), "+1:02:03");
    }

    /// The search budget on the app's side: building the screen's rows for takod's most
    /// entries takes well under a frame (takod's FTS5 search itself is 3.4's bench: under
    /// 50 ms over a million entries).
    #[test]
    fn rows_for_a_full_page_build_within_a_frame() {
        let entries: Vec<Item> = (0..LIMIT)
            .map(|i| Item {
                body: Some("line\n".repeat(40)),
                tool_name: Some(if i % 3 == 0 { "Edit" } else { "Bash" }.into()),
                file_path: Some(format!("src/f{}.rs", i % 50)),
                ..item(
                    i,
                    if i % 2 == 0 {
                        "tool_call"
                    } else {
                        "assistant_text"
                    },
                    "x",
                )
            })
            .collect();
        let f = Filters {
            group: Some(Group::Edit),
            ..Filters::default()
        };
        let started = std::time::Instant::now();
        for _ in 0..10 {
            let r = rows(&entries, &f);
            assert!(!r.is_empty());
            let _ = options(entries.iter().map(|e| &e.file_path));
        }
        let each = started.elapsed() / 10;
        // A debug build; release is about ten times faster.
        assert!(each.as_millis() < 16, "{each:?}");
    }
}
