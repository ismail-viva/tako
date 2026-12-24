//! Watch mode's view model: what a session's transcript entries look like on screen, which of
//! them the filters show, and which `transcript.query` asks takod for them. Pure, so it is
//! tested without a window.
//!
//! Every entry has one [`Kind`], which the popup on `f` picks from. What isn't picked is folded
//! into one quiet line between the entries that show, so nothing goes missing unsaid.

use tako_proto::transcript::{Item, QueryParams};

/// Entries asked for per query: takod's most.
pub(crate) const LIMIT: u32 = 1000;

/// A kind of entry, as the Activity screen groups them.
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

/// Whether this is what an edit answers when it worked.
fn is_receipt(look: Look, tool: &str) -> bool {
    look == Look::Output && EDIT_TOOLS.contains(&tool.to_ascii_lowercase().as_str())
}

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

/// What the popup on `f` picks from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// What the agent was asked, slash commands too.
    Prompt,
    /// The agent's words.
    Output,
    /// Stored summaries, and the reply that closes a turn.
    Summary,
    /// The agent's reasoning.
    Thinking,
    /// Reads, searches, skills and connected servers' tools.
    Tool,
    /// Tool calls that write a file.
    Edit,
    /// Shell commands.
    Command,
    /// What tools gave back.
    Result,
    /// Failed tools, and the CLI's errors.
    Error,
    /// Between agents.
    Message,
    /// The CLI's own lines.
    System,
}

impl Kind {
    /// Every kind, in the popup's order.
    pub(crate) const ALL: [Self; 11] = [
        Self::Prompt,
        Self::Output,
        Self::Summary,
        Self::Thinking,
        Self::Tool,
        Self::Edit,
        Self::Command,
        Self::Result,
        Self::Error,
        Self::Message,
        Self::System,
    ];

    /// Its name in the popup.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Prompt => "Prompts",
            Self::Output => "Agent outputs",
            Self::Summary => "Summaries",
            Self::Thinking => "Thinking",
            Self::Tool => "Tool calls",
            Self::Edit => "File edits",
            Self::Command => "Commands",
            Self::Result => "Tool outputs",
            Self::Error => "Errors",
            Self::Message => "Agent messages",
            Self::System => "System lines",
        }
    }

    /// What it covers, in a few words.
    #[must_use]
    pub(crate) fn about(self) -> &'static str {
        match self {
            Self::Prompt => "What the agent was asked",
            Self::Output => "What the agent says",
            Self::Summary => "How a turn or a session ended",
            Self::Thinking => "The agent's reasoning",
            Self::Tool => "Reads, searches, skills, MCP",
            Self::Edit => "Changed lines, file by file",
            Self::Command => "What it ran in the shell",
            Self::Result => "What tools and commands gave back",
            Self::Error => "Failed calls and CLI errors",
            Self::Message => "Between agents",
            Self::System => "The CLI's own notes",
        }
    }

    /// The kind an entry drawn as `look` belongs to. None for what always shows: a question for
    /// you, and the line that stands for what is folded.
    #[must_use]
    pub(crate) fn of(look: Look) -> Option<Self> {
        Some(match look {
            Look::Prompt | Look::Slash => Self::Prompt,
            Look::Reply => Self::Output,
            Look::Summary => Self::Summary,
            Look::Thinking => Self::Thinking,
            Look::Tool | Look::Chip => Self::Tool,
            Look::Edit => Self::Edit,
            Look::Command => Self::Command,
            Look::Output => Self::Result,
            Look::Error => Self::Error,
            Look::Message => Self::Message,
            Look::System => Self::System,
            Look::Permission | Look::Strip => return None,
        })
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// The kinds that show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kinds(u16);

impl Kinds {
    /// Every kind.
    pub(crate) const ALL: Self = Self((1 << Kind::ALL.len()) - 1);
    /// None of them.
    pub(crate) const NONE: Self = Self(0);

    /// Whether `kind` shows.
    #[must_use]
    pub(crate) fn has(self, kind: Kind) -> bool {
        self.0 & kind.bit() != 0
    }

    /// Turns `kind` on or off.
    pub(crate) fn toggle(&mut self, kind: Kind) {
        self.0 ^= kind.bit();
    }

    /// These, in a few words: `Prompts, agent outputs, summaries`, `Commands + 4`.
    #[must_use]
    pub(crate) fn words(self) -> String {
        if self == Self::ALL {
            return "Everything".to_owned();
        }
        if self == Self::default() {
            return "Prompts, outputs, summaries".to_owned();
        }
        let on: Vec<&str> = Kind::ALL
            .into_iter()
            .filter(|k| self.has(*k))
            .map(Kind::label)
            .collect();
        match on.as_slice() {
            [] => "Nothing".to_owned(),
            [one] => (*one).to_owned(),
            [one, two] => format!("{one}, {}", two.to_lowercase()),
            [one, rest @ ..] => format!("{one} + {}", rest.len()),
        }
    }

    /// Whether a row shows. The reply that closes a turn is an output and a summary.
    fn shows(self, r: &Row) -> bool {
        (r.last_word && self.has(Kind::Summary)) || Kind::of(r.look).is_none_or(|k| self.has(k))
    }
}

impl Default for Kinds {
    /// The conversation: prompts, what the agent says and summaries.
    fn default() -> Self {
        Self(Kind::Prompt.bit() | Kind::Output.bit() | Kind::Summary.bit())
    }
}

/// The page's filters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// The kinds that show (f).
    pub(crate) kinds: Kinds,
    /// The search box's text.
    pub(crate) search: String,
    /// Only what failed (E).
    pub(crate) failed: bool,
}

impl Filters {
    /// The query for `session`'s entries: every kind, since what isn't picked is counted.
    #[must_use]
    pub(crate) fn params(&self, session: &str) -> QueryParams {
        QueryParams {
            session: Some(session.to_owned()),
            search: fts(&self.search),
            limit: Some(LIMIT),
            bodies: true,
            ..QueryParams::default()
        }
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
    /// What isn't picked between two entries that show, in one line.
    Strip,
    /// A skill or a connected server's tool.
    Chip,
    /// A slash command you gave.
    Slash,
}

impl Look {
    fn of(kind: &str, tool: Option<&str>, summary: &str) -> Self {
        match kind {
            "user_input" if summary.trim_start().starts_with('/') && !summary.contains('\n') => {
                Self::Slash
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
    /// What a strip folds: how many of each kind.
    pub(crate) folds: Vec<(Kind, usize)>,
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

/// The rows for `entries` (oldest first) under `filters`. What isn't picked between two entries
/// that show is one strip; a strip whose id is in `open` is followed by what it folds.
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
        .map(|e| {
            let tool = e.tool_name.as_deref();
            let body = e
                .body
                .as_ref()
                .filter(|b| b.trim() != e.summary.trim())
                .cloned();
            times.push(e.ts);
            Row {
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
                folds: Vec::new(),
            }
        })
        .collect();
    // A search leaves gaps, so what ends a turn isn't known.
    link(&mut rows, filters.search.is_empty());
    answer(&mut rows, &times);
    // "The file has been updated" says nothing its edit's tick doesn't.
    rows.retain(|r| !(r.joined && is_receipt(r.look, &r.tool)));
    if filters.failed {
        let keep: Vec<bool> = (0..rows.len())
            .map(|i| {
                rows[i].look == Look::Error
                    || (rows[i].ok == Some(false) && rows.get(i + 1).is_some_and(|n| n.joined))
            })
            .collect();
        let mut keep = keep.into_iter();
        rows.retain(|_| keep.next().unwrap_or(false));
    } else {
        rows = fold(rows, filters.kinds, open);
    }
    name(&mut rows);
    rows
}

/// The id of the strip that starts at the entry `first`.
#[must_use]
pub(crate) fn strip_id(first: &str) -> String {
    format!("strip:{first}")
}

/// The entry that a strip's id starts at.
#[must_use]
pub(crate) fn strip_first(id: &str) -> Option<&str> {
    id.strip_prefix("strip:")
}

/// Whether a strip says that `kind` was folded. The rest comes and goes with the work, and a
/// line for each thought or note between two calls would say little.
fn told(kind: Kind) -> bool {
    !matches!(kind, Kind::Thinking | Kind::System | Kind::Result)
}

/// Folds each run of rows that `kinds` leaves out into a strip; an open strip keeps its rows
/// after it. A call's answer stays with a call that shows.
fn fold(rows: Vec<Row>, kinds: Kinds, open: &std::collections::HashSet<String>) -> Vec<Row> {
    if kinds == Kinds::ALL {
        return rows;
    }
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    let mut run: Vec<Row> = Vec::new();
    // Whether the row before was pushed as it is.
    let mut shown = false;
    for mut r in rows {
        if (r.joined && shown) || kinds.shows(&r) {
            close(&mut out, &mut run, open);
            // Without its call it stands alone.
            r.joined &= shown;
            out.push(r);
            shown = true;
        } else {
            run.push(r);
            shown = false;
        }
    }
    close(&mut out, &mut run, open);
    out
}

/// Ends a run of folded rows with its strip.
fn close(out: &mut Vec<Row>, run: &mut Vec<Row>, open: &std::collections::HashSet<String>) {
    let folds: Vec<(Kind, usize)> = Kind::ALL
        .into_iter()
        .filter(|k| told(*k))
        .map(|k| {
            (
                k,
                run.iter().filter(|r| Kind::of(r.look) == Some(k)).count(),
            )
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    let first = run.first().map(|r| (strip_id(&r.id), r.time.clone()));
    let Some((id, time)) = first.filter(|_| !folds.is_empty()) else {
        run.clear();
        return;
    };
    let shown = open.contains(&id);
    let said: Vec<String> = folds.iter().map(|(k, n)| counted(*k, *n)).collect();
    out.push(Row {
        id,
        time,
        kind: "Folded",
        look: Look::Strip,
        summary: said.join(" · "),
        tool: String::new(),
        file: None,
        body: None,
        lead: false,
        joined: false,
        last_word: false,
        turn: 0,
        ok: None,
        took: String::new(),
        folds,
    });
    if shown {
        out.append(run);
    } else {
        run.clear();
    }
}

/// `1 edit`, `12 tool calls`, `2 failed`.
#[must_use]
pub(crate) fn counted(kind: Kind, n: usize) -> String {
    let (one, many) = match kind {
        Kind::Prompt => ("prompt", "prompts"),
        Kind::Output => ("reply", "replies"),
        Kind::Summary => ("summary", "summaries"),
        Kind::Thinking => ("thought", "thoughts"),
        Kind::Tool => ("tool call", "tool calls"),
        Kind::Edit => ("edit", "edits"),
        Kind::Command => ("command", "commands"),
        Kind::Result => ("output", "outputs"),
        Kind::Error => ("failed", "failed"),
        Kind::Message => ("message", "messages"),
        Kind::System => ("note", "notes"),
    };
    format!("{n} {}", if n == 1 { one } else { many })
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
            // A slash command is yours, not the agent's.
            Look::System | Look::Message | Look::Slash => {}
            _ => {
                r.lead = !named;
                named = true;
            }
        }
    }
}

/// How many entries there are of each kind, as the popup shows them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts([usize; Kind::ALL.len()]);

impl Counts {
    /// The counts of `entries`.
    #[must_use]
    pub(crate) fn of(entries: &[Item]) -> Self {
        let mut c = Self::default();
        for e in entries {
            let look = Look::of(&e.kind, e.tool_name.as_deref(), &e.summary);
            if is_receipt(look, e.tool_name.as_deref().unwrap_or_default()) {
                continue;
            }
            if let Some(kind) = Kind::of(look) {
                c.0[kind as usize] += 1;
            }
        }
        c
    }

    /// The entries of `kind`.
    #[must_use]
    pub(crate) fn get(self, kind: Kind) -> usize {
        self.0[kind as usize]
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

    /// Every kind.
    pub(crate) fn everything() -> Filters {
        Filters {
            kinds: Kinds::ALL,
            ..Filters::default()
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
        let r = rows(&sample(), &everything());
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
        rows(entries, &everything())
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
            ..everything()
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

    fn kinds_of(on: &[Kind]) -> Filters {
        let mut kinds = Kinds::NONE;
        for k in on {
            kinds.toggle(*k);
        }
        Filters {
            kinds,
            ..Filters::default()
        }
    }

    fn ids(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn a_page_starts_with_the_conversation_and_folds_the_work() {
        let f = Filters::default();
        let r = rows(&sample(), &f);
        assert_eq!(ids(&r), ["e0", "strip:e1", "e6", "e7"]);
        // The work between them is one strip that says what it folds; opened, its rows follow.
        let strip = &r[1];
        assert_eq!(strip.look, Look::Strip);
        assert_eq!(strip.summary, "1 tool call · 1 edit · 1 command");
        let open = std::collections::HashSet::from([strip.id.clone()]);
        assert_eq!(rows_with(&sample(), &f, &open).len(), 9);
        // Every kind is asked for: what is folded is counted here.
        assert!(f.params("s1").kinds.is_empty());
    }

    #[test]
    fn the_kinds_that_are_picked_show() {
        let s = sample();
        let show = |on: &[Kind]| {
            let r = rows(&s, &kinds_of(on));
            ids(&r).into_iter().map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(show(&[Kind::Edit]), ["strip:e0", "e3", "strip:e4"]);
        // A thought alone gets no line of its own.
        assert_eq!(
            show(&[Kind::Prompt, Kind::Tool, Kind::Edit, Kind::Command]),
            ["e0", "e2", "e3", "e4", "strip:e5"]
        );
        // The reply that closes a turn is an output and a summary.
        let last = [
            item(0, "user_input", "Add it"),
            tool(1, "Read", None),
            item(2, "assistant_text", "Added."),
        ];
        for k in [Kind::Output, Kind::Summary] {
            assert_eq!(ids(&rows(&last, &kinds_of(&[k]))), ["strip:e0", "e2"]);
        }
        assert_eq!(rows(&s, &everything()).len(), s.len());
    }

    #[test]
    fn an_edits_receipt_is_its_tick() {
        let out = |seq, kind: &str| Item {
            tool_name: Some("Edit".into()),
            ..item(seq, kind, "The file has been updated.")
        };
        let s = [tool(0, "Edit", None), out(1, "tool_result")];
        let r = rows(&s, &everything());
        assert_eq!((ids(&r), r[0].ok), (vec!["e0"], Some(true)));
        assert_eq!(Counts::of(&s).get(Kind::Result), 0);
        // One that failed says why.
        let s = [tool(0, "Edit", None), out(1, "error")];
        assert_eq!(ids(&rows(&s, &everything())), ["e0", "e1"]);
    }

    #[test]
    fn a_question_for_you_always_shows() {
        let s = [item(0, "permission", "Run it?"), item(1, "error", "no")];
        let r = rows(&s, &kinds_of(&[Kind::Prompt]));
        assert_eq!(ids(&r), ["e0", "strip:e1"]);
        assert_eq!(r[1].summary, "1 failed");
    }

    #[test]
    fn a_calls_answer_stays_with_the_call_that_shows() {
        let out = |seq, kind: &str| Item {
            tool_name: Some("Bash".into()),
            ..item(seq, kind, "text")
        };
        let s = [tool(0, "Bash", None), out(1, "tool_result")];
        // The call shows: its answer is there, to open with it.
        let r = rows(&s, &kinds_of(&[Kind::Command]));
        assert_eq!((ids(&r), r[1].joined), (vec!["e0", "e1"], true));
        // Only the answers show: each stands alone, and still says how the call went.
        let r = rows(&s, &kinds_of(&[Kind::Result]));
        assert_eq!((ids(&r), r[1].joined), (vec!["strip:e0", "e1"], false));
        // Only what failed: the call and why.
        let s = [
            tool(0, "Bash", None),
            out(1, "tool_result"),
            tool(2, "Bash", None),
            out(3, "error"),
        ];
        let f = Filters {
            failed: true,
            ..Filters::default()
        };
        assert_eq!(ids(&rows(&s, &f)), ["e2", "e3"]);
    }

    #[test]
    fn the_filter_says_what_it_shows() {
        let words = |on: &[Kind]| kinds_of(on).kinds.words();
        assert_eq!(Kinds::default().words(), "Prompts, outputs, summaries");
        assert_eq!(Kinds::ALL.words(), "Everything");
        assert_eq!(words(&[Kind::Edit]), "File edits");
        assert_eq!(words(&[Kind::Tool, Kind::Edit]), "Tool calls, file edits");
        assert_eq!(
            words(&[Kind::Tool, Kind::Edit, Kind::Error]),
            "Tool calls + 2"
        );
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(k as usize, i, "{k:?} is where its bit and its count are");
            assert!(!k.label().is_empty() && !k.about().is_empty());
        }
    }

    #[test]
    fn the_search_goes_to_takod() {
        let f = Filters {
            search: "cook \"rac".into(),
            ..Filters::default()
        };
        let p = f.params("s1");
        assert_eq!(p.session.as_deref(), Some("s1"));
        assert_eq!(p.search.as_deref(), Some("\"cook\"* \"\"\"rac\"*"));
        assert_eq!(p.limit, Some(LIMIT));
        assert!(p.bodies && p.kinds.is_empty());
        assert_eq!(fts("   "), None);
    }

    #[test]
    fn counts_and_times() {
        let c = Counts::of(&sample());
        assert_eq!((c.get(Kind::Prompt), c.get(Kind::Result)), (1, 1));
        assert_eq!((c.get(Kind::Edit), c.get(Kind::Error)), (1, 0));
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
        let f = Filters::default();
        let started = std::time::Instant::now();
        for _ in 0..10 {
            let r = rows(&entries, &f);
            assert!(!r.is_empty());
            let _ = Counts::of(&entries);
        }
        let each = started.elapsed() / 10;
        // A debug build; release is about ten times faster.
        assert!(each.as_millis() < 16, "{each:?}");
    }
}
