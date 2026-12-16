//! Watch mode's view model (step 7.8): what a session's transcript entries look like on screen,
//! and which `transcript.query` the filters ask takod for. Pure, so it is tested without a
//! window.
//!
//! Entries come from 3.4's parsers through `transcript_entry`, so a finished session reads the
//! same after its worktree is gone. The plan's kinds are groups of the stored kinds: a message
//! (prompts, replies, thinking, agent messages, summaries), a tool call, an edit (a tool call
//! that writes a file), a command (a shell tool call) and a result (tool results, errors and
//! permission prompts).

use tako_proto::transcript::{Item, QueryParams, SessionInfo};

/// Entries asked for per query: takod's most.
pub(crate) const LIMIT: u32 = 1000;

/// What the screen shows of each kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum View {
    /// Prompts, replies and summaries only (`watch.default_view`).
    Minimal,
    /// Every entry.
    #[default]
    Everything,
}

/// The stored kinds the minimal view keeps, as the design's MINIMAL list.
pub(crate) const MINIMAL: &[&str] = &["user_input", "assistant_text", "summary"];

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

/// The group of one entry.
#[must_use]
pub(crate) fn group(kind: &str, tool: Option<&str>) -> Group {
    match kind {
        "tool_call" => {
            let tool = tool.unwrap_or_default().to_ascii_lowercase();
            if EDIT_TOOLS.contains(&tool.as_str()) {
                Group::Edit
            } else if COMMAND_TOOLS.contains(&tool.as_str()) {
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
}

impl Filters {
    /// The next kind filter: every kind, then each group, then every kind again. A kind
    /// filter shows everything, so it also leaves the minimal view.
    pub(crate) fn cycle_group(&mut self) {
        self.group = match self.group {
            None => Some(Group::ALL[0]),
            Some(g) => Group::ALL
                .iter()
                .position(|x| *x == g)
                .and_then(|i| Group::ALL.get(i + 1).copied()),
        };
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
            (None, View::Minimal) => MINIMAL.iter().map(|k| (*k).to_owned()).collect(),
            (None, View::Everything) => Vec::new(),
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
            || self.view == View::Minimal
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

/// One entry on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// The entry's id.
    pub(crate) id: String,
    /// Time since the first entry shown (`+3:07`).
    pub(crate) time: String,
    /// Its kind's label.
    pub(crate) kind: &'static str,
    /// Its group.
    pub(crate) group: Group,
    /// One line.
    pub(crate) summary: String,
    /// The file it touched, else the tool.
    pub(crate) meta: String,
    /// The file it touched (o opens it).
    pub(crate) file: Option<String>,
    /// The full content, when it says more than the summary.
    pub(crate) body: Option<String>,
    /// Thinking is dimmed.
    pub(crate) dim: bool,
    /// Prompts are bold.
    pub(crate) strong: bool,
}

/// The rows for `entries` (oldest first) under `filters`.
#[must_use]
pub(crate) fn rows(entries: &[Item], filters: &Filters) -> Vec<Row> {
    let start = entries.iter().map(|e| e.ts).find(|ts| *ts > 0).unwrap_or(0);
    entries
        .iter()
        .filter(|e| filters.view == View::Everything || MINIMAL.contains(&e.kind.as_str()))
        .filter_map(|e| {
            let g = group(&e.kind, e.tool_name.as_deref());
            if filters.group.is_some_and(|want| want != g) {
                return None;
            }
            let body = e
                .body
                .as_ref()
                .filter(|b| b.trim() != e.summary.trim())
                .cloned();
            Some(Row {
                id: e.id.clone(),
                time: elapsed(start, e.ts),
                kind: kind_label(&e.kind, e.tool_name.as_deref()),
                group: g,
                summary: e.summary.clone(),
                meta: e
                    .file_path
                    .clone()
                    .or_else(|| e.tool_name.clone())
                    .unwrap_or_default(),
                file: e.file_path.clone(),
                body,
                dim: e.kind == "thinking",
                strong: e.kind == "user_input",
            })
        })
        .collect()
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

/// A session tab's label (`#2 completed`).
#[must_use]
pub(crate) fn tab_label(s: &SessionInfo) -> String {
    format!("#{} {}", s.seq, s.status)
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
                body: Some("fn export() {}\nfn csv() {}".into()),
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
        assert!(r[0].strong && r[1].dim);
        assert_eq!(r[2].meta, "src/export.rs");
        assert_eq!(r[4].meta, "Bash");
        assert_eq!(r[0].time, "+0:00");
        assert_eq!(r[7].time, "+7:07");
        // A body only when it says more than the summary.
        assert!(r[3].body.is_some() && r[0].body.is_none());
        assert_eq!(group("tool_call", Some("apply_patch")), Group::Edit);
        assert_eq!(group("tool_call", Some("exec_command")), Group::Command);
        assert_eq!(group("error", None), Group::Result);
        assert_eq!(group("message_in", None), Group::Message);
    }

    #[test]
    fn minimal_keeps_prompts_replies_and_summaries() {
        let f = Filters {
            view: View::Minimal,
            ..Filters::default()
        };
        let r = rows(&sample(), &f);
        assert_eq!(
            r.iter().map(|r| r.kind).collect::<Vec<_>>(),
            ["Prompt", "Reply", "Summary"]
        );
        assert_eq!(f.params("s1").kinds, MINIMAL);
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
    fn counts_and_tabs() {
        assert_eq!(count_line(8, 8, false), "8 entries");
        assert_eq!(count_line(3, 8, true), "3 matching entries");
        assert_eq!(
            count_line(1000, 1000, false),
            "1000 entries (the newest 1,000)"
        );
        let s = SessionInfo {
            id: "s1".into(),
            handle: "nova@SHOP-1.be".into(),
            seq: 2,
            status: "completed".into(),
        };
        assert_eq!(tab_label(&s), "#2 completed");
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
