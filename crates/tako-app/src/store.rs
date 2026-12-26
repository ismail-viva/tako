//! The app's typed store: everything the views read, changed only by [`Store::apply`].
//!
//! The connection ([`crate::connection`]) turns the daemon's answers and events into
//! [`Update`]s; the reducer is pure, so its rules are tested without a window or a daemon.

use std::collections::BTreeMap;

use crate::keys::bindings::Binding;
use serde_json::Value;
use tako_core::workflow::handoff::Output;
use tako_proto::approval::ApprovalRow;
use tako_proto::detail::Detail;
use tako_proto::setup::{Board, Counts, Summary};

use crate::theme::Choice;

/// The link to takod, as the views show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Link {
    /// Connecting (or starting takod) for the first time.
    Connecting,
    /// Connected and subscribed.
    Live {
        /// takod's version from its hello.
        daemon_version: String,
    },
    /// The connection dropped (or never came up) and is being retried.
    Reconnecting {
        /// Tries since it was last live.
        attempt: u32,
        /// Why the last try failed.
        error: String,
    },
    /// takod was stopped on purpose (a `daemon.stop` call or a stop signal); the app leaves it stopped until the
    /// user starts it.
    Stopped,
}

/// The theme rows and the settings that pick one, as read from takod.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Look {
    /// `theme` table rows.
    pub(crate) themes: Vec<Value>,
    /// The `ui.theme*` settings.
    pub(crate) choice: Choice,
    /// The settings the platform integration applies.
    pub(crate) native: NativeSettings,
    /// `ui.font`, `ui.font_mono` and `ui.font_size`.
    pub(crate) text: TextSettings,
    /// `ui.glass` and `ui.glass_opacity`.
    pub(crate) glass: crate::glass::GlassSettings,
}

/// The interface font, the code font and the interface size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TextSettings {
    /// `System` or an installed family.
    pub(crate) ui: String,
    /// The bundled Nerd Font or an installed family.
    pub(crate) mono: String,
    /// Points, 11 to 16.
    pub(crate) size: u8,
}

impl Default for TextSettings {
    /// The settings' seeded defaults.
    fn default() -> Self {
        Self {
            ui: "System".into(),
            mono: crate::components::icon::NERD_FAMILY.into(),
            size: 13,
        }
    }
}

/// The settings [`crate::platform`] applies: `ui.launch_at_login`, `ui.menu_bar` and
/// `ui.accent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NativeSettings {
    /// Register Tako as a login item.
    pub(crate) launch_at_login: bool,
    /// Show the Needs you count on the app icon and its menu.
    pub(crate) menu_bar: bool,
    /// `auto` (the system's accent, else the theme's own) or a named accent.
    pub(crate) accent: String,
}

impl Default for NativeSettings {
    /// The settings' seeded defaults.
    fn default() -> Self {
        Self {
            launch_at_login: false,
            menu_bar: true,
            accent: "auto".into(),
        }
    }
}

/// A workspace the New task overlay offers: its code and display name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Pick {
    /// What takod is sent (`be`).
    pub(crate) code: String,
    /// What the chip says (`Backend`).
    pub(crate) name: String,
}

/// A project, as the switcher shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProjectInfo {
    /// Its id.
    pub(crate) id: String,
    /// Display name.
    pub(crate) name: String,
    /// Task key prefix (`SHOP`).
    pub(crate) key: String,
    /// How many workspaces it has.
    pub(crate) workspaces: usize,
    /// Its active workspaces, in takod's order.
    pub(crate) workspace_picks: Vec<Pick>,
}

/// The setup rows the Projects screen is drawn from, read with the project list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Setup {
    /// Every project row, archived ones too.
    pub(crate) projects: Vec<Value>,
    /// Every workspace row.
    pub(crate) workspaces: Vec<Value>,
    /// Every agent row.
    pub(crate) agents: Vec<Value>,
    /// Every project role default row.
    pub(crate) role_defaults: Vec<Value>,
    /// Every setting row (`scope`, `scope_id`, `key`, `value_json`).
    pub(crate) settings: Vec<Value>,
    /// Every agent CLI adapter row.
    pub(crate) cli_adapters: Vec<Value>,
    /// Every keybinding row, disabled ones too.
    pub(crate) keybindings: Vec<Value>,
    /// Every prompt template row.
    pub(crate) templates: Vec<Value>,
    /// Every task type row, global and per project.
    pub(crate) task_types: Vec<Value>,
    /// Every workflow definition row.
    pub(crate) workflows: Vec<Value>,
    /// Every task source row, archived ones too.
    pub(crate) sources: Vec<Value>,
    /// Every workflow mapping row (which workflow a type uses per level).
    pub(crate) mappings: Vec<Value>,
    /// Every role row, built-in and yours, archived ones too.
    pub(crate) roles: Vec<Value>,
    /// Every stage type row of yours, archived ones too.
    pub(crate) stage_types: Vec<Value>,
}

impl Setup {
    /// The `code`s of `rows` that aren't archived.
    fn codes(rows: &[Value]) -> Vec<String> {
        rows.iter()
            .filter(|r| r["archived_at"].is_null())
            .filter_map(|r| r["code"].as_str().map(str::to_owned))
            .collect()
    }

    /// The codes of the roles a workflow may name.
    #[must_use]
    pub(crate) fn role_codes(&self) -> Vec<String> {
        Self::codes(&self.roles)
    }

    /// The codes of the stage types of yours a workflow may name.
    #[must_use]
    pub(crate) fn stage_type_codes(&self) -> Vec<String> {
        Self::codes(&self.stage_types)
    }

    /// What a stage of each of your types passes on, by the type's code.
    #[must_use]
    pub(crate) fn stage_type_passes(&self) -> BTreeMap<String, Vec<Output>> {
        self.stage_types
            .iter()
            .filter_map(|r| {
                let passes = serde_json::from_str(r["passes_json"].as_str()?).ok()?;
                Some((r["code"].as_str()?.to_owned(), passes))
            })
            .collect()
    }
}

/// Session and task rows, for the Agents screen's current work and history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WorkRows {
    /// Every session row.
    pub(crate) sessions: Vec<Value>,
    /// Every task row.
    pub(crate) tasks: Vec<Value>,
}

/// What the connection reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Update {
    /// A try to connect (and start takod if needed) began.
    Connecting,
    /// Connected and subscribed; `counts` were read after subscribing, so no event is missed.
    Connected {
        /// takod's version.
        daemon_version: String,
        /// The counts at connect time.
        counts: Counts,
    },
    /// Fresh counts, read after an event that changes them.
    Counts(Counts),
    /// The dashboard's lists, read after any event.
    Summary(Summary),
    /// The Tasks screen's tasks, read after any event.
    Board(Board),
    /// A try failed or the live connection dropped.
    Disconnected {
        /// Why.
        error: String,
    },
    /// The live connection ended because takod was stopped on purpose.
    Stopped,
    /// Fresh theme rows and theme settings.
    Look(Look),
    /// The projects that aren't archived, in takod's order.
    Projects(Vec<ProjectInfo>),
    /// The Projects screen's rows, read with the project list.
    Setup(Box<Setup>),
    /// The answer to a Projects screen change: what changed, or why takod refused it.
    SetupDone(Result<String, String>),
    /// A test launch of the CLI `code`: what its program answered, or why it couldn't be asked.
    AdapterTested {
        /// The CLI's code.
        code: String,
        /// takod's answer.
        result: Result<tako_proto::setup::AdapterTest, String>,
    },
    /// Settings' daemon status, or why it can't be read.
    Daemon(Result<Box<tako_proto::setup::DaemonInfo>, String>),
    /// Settings' template preview: the body sent and takod's rendering of it.
    Preview {
        /// The body as sent.
        body: String,
        /// The rendering, or why the body is refused.
        result: Result<tako_proto::setup::Preview, String>,
    },
    /// Tasks, sessions and agents for the command palette.
    Finder(Finder),
    /// Session and task rows for the Agents screen, read with the palette's.
    Work(Box<WorkRows>),
    /// The answer to a New task request: the new task's key, or why takod refused it.
    TaskCreated(Result<String, String>),
    /// The project a folder is, or why takod can't open it.
    ProjectOpened(Result<Box<tako_proto::setup::ProjectOpened>, String>),
    /// The answer to a priority or queue change: what changed, or why takod refused it.
    TaskChanged(Result<String, String>),
    /// The watched task's detail, read when opened and after any event, or why takod refused
    /// it (the task is gone).
    Detail(Result<Box<Detail>, String>),
    /// The changed lines of a file of a task's commit.
    CommitDiff {
        /// What was asked.
        params: tako_proto::detail::CommitDiffParams,
        /// The lines, or why takod can't read them.
        result: Result<tako_proto::detail::CommitDiff, String>,
    },
    /// A workflow definition for the builder, or why takod refused it.
    Workflow(Result<Box<tako_proto::setup::WorkflowView>, String>),
    /// A builder change went through: the definition to read again and a toast.
    WorkflowDone(crate::workflows::Done, Result<(String, String), String>),
    /// A dry run's answer.
    DryRun(Result<tako_proto::setup::DryRun, String>),
    /// A source import preview's answer.
    SourcePreview(Result<tako_proto::setup::SourcePreviewResult, String>),
    /// A task takod tells you is done, for a system notification.
    TaskDone {
        /// `SHOP-42`.
        key: String,
        /// Its title.
        title: String,
    },
    /// The task of a merge on Needs you.
    TaskRead {
        /// The key asked for.
        key: String,
        /// The read, or why takod refused it.
        result: Result<Box<tako_proto::detail::Detail>, String>,
    },
    /// A written task's setup, to review it (by the id or key asked for).
    Intake {
        /// What was asked for.
        id: String,
        /// The read, or why takod refused it.
        result: Result<Box<tako_proto::setup::IntakeView>, String>,
    },
    /// takod opened a task's writer, or why it didn't.
    WriterOpened(Result<crate::rewrite::Writer, String>),
    /// A task's workspaces and your shell in each, or why takod can't say.
    Shells {
        /// The task's key.
        task: String,
        /// The answer.
        result: Result<Vec<tako_proto::session::ShellInfo>, String>,
    },
    /// The pending approvals, read after any event.
    Approvals(Vec<ApprovalRow>),
    /// The answer to a decision: what was decided, or why takod refused it.
    Decided(Result<ApprovalRow, String>),
    /// Every approval, decided ones too, or why they can't be read.
    DecidedList(Result<Vec<ApprovalRow>, String>),
    /// The keybinding rows (built-ins first, then yours) and the leader key.
    Keys {
        /// The rows that aren't disabled.
        rows: Vec<Binding>,
        /// `keys.leader`, lower case (`space`).
        leader: String,
    },
    /// A terminal pane's attach, grid stream, scrollback or call result.
    Term(crate::terminal::TermEvent),
    /// Watch mode's entries for the query they answer, or why takod refused it.
    Transcript {
        /// The query.
        params: tako_proto::transcript::QueryParams,
        /// The entries and sessions.
        result: Result<tako_proto::transcript::QueryResult, String>,
    },
    /// The Activity screen's feed, with the params it answers.
    Feed {
        /// The params.
        params: tako_proto::setup::FeedParams,
        /// The entries.
        result: Result<tako_proto::setup::Feed, String>,
    },
    /// The Usage screen's report, with the params it answers.
    Usage {
        /// The params.
        params: tako_proto::usage::ReportParams,
        /// The report.
        result: Result<tako_proto::usage::Report, String>,
    },
}

/// One thing the palette can find: a task, a session or an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// Its id.
    pub(crate) id: String,
    /// What the row says (`SHOP-42 Add CSV export`).
    pub(crate) label: String,
    /// The dim text beside it (a status or a role).
    pub(crate) hint: String,
}

/// What the palette searches besides commands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Finder {
    /// Tasks.
    pub(crate) tasks: Vec<Found>,
    /// Sessions.
    pub(crate) sessions: Vec<Found>,
    /// Agents.
    pub(crate) agents: Vec<Found>,
    /// The Sessions screen's list: open sessions by task, then agent.
    pub(crate) rows: Vec<SessionRow>,
}

/// One session on the Sessions screen's list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionRow {
    /// Its id.
    pub(crate) id: String,
    /// Its handle (`nova@SHOP-42`).
    pub(crate) handle: String,
    /// Its status (`running`).
    pub(crate) status: String,
    /// Its task's key (`SHOP-42`).
    pub(crate) task_key: String,
    /// Its task's title.
    pub(crate) task: String,
    /// Its agent's name.
    pub(crate) agent: String,
}

/// The main area's state: what a screen shows instead of, or with, its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Screen<'a> {
    /// Nothing loaded yet.
    Loading,
    /// Nothing loaded and the daemon can't be reached.
    Error(&'a str),
    /// Nothing loaded and takod was stopped on purpose.
    Stopped,
    /// Loaded, and there is nothing yet (no projects and no tasks).
    Empty,
    /// Loaded counts (possibly stale while reconnecting: see [`Store::banner`]).
    Counts(&'a Counts),
}

/// The app's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Store {
    /// The link to takod.
    pub(crate) link: Link,
    /// The last counts read; kept while reconnecting so the window doesn't go blank.
    pub(crate) counts: Option<Counts>,
    /// How many times the connection came back after dropping.
    pub(crate) reconnects: u32,
    /// Theme rows and settings from takod, once read.
    pub(crate) look: Option<Look>,
    /// The projects, once read.
    pub(crate) projects: Vec<ProjectInfo>,
    /// The Projects screen's rows, once read.
    pub(crate) setup: Option<Box<Setup>>,
    /// Tasks, sessions and agents for the palette.
    pub(crate) finder: Finder,
    /// Session and task rows for the Agents screen, once read.
    pub(crate) work: Option<Box<WorkRows>>,
    /// The keybinding rows and leader key from takod, once read.
    pub(crate) keys: Option<(Vec<Binding>, String)>,
    /// The dashboard's lists, once read.
    pub(crate) summary: Option<Summary>,
    /// The Tasks screen's tasks.
    pub(crate) board: Option<Board>,
    /// The detail of the task the detail screen shows, once read.
    pub(crate) detail: Option<Result<Box<Detail>, String>>,
    /// The pending approvals (Needs you), once read.
    pub(crate) approvals: Option<Vec<ApprovalRow>>,
    /// Settings' daemon status, once asked for.
    pub(crate) daemon: Option<Result<Box<tako_proto::setup::DaemonInfo>, String>>,
    /// The last test launch of each CLI, by code.
    pub(crate) adapter_tests: Vec<(String, tako_proto::setup::AdapterTest)>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            link: Link::Connecting,
            counts: None,
            reconnects: 0,
            look: None,
            projects: Vec::new(),
            setup: None,
            finder: Finder::default(),
            work: None,
            keys: None,
            summary: None,
            board: None,
            detail: None,
            approvals: None,
            daemon: None,
            adapter_tests: Vec::new(),
        }
    }
}

impl Store {
    /// Applies one update; answers whether anything the views read changed.
    pub(crate) fn apply(&mut self, update: Update) -> bool {
        // Only the part an update replaces is compared: copying the whole store to compare it
        // (a 5,000-task board, the dashboard and the finder) cost more than everything else
        // the window did with an update.
        match update {
            // A retry keeps showing Reconnecting (with its attempt count); only the first
            // try shows Connecting.
            Update::Connecting => {
                self.counts.is_none()
                    && !matches!(self.link, Link::Reconnecting { .. } | Link::Stopped)
                    && set(&mut self.link, Link::Connecting)
            }
            Update::Connected {
                daemon_version,
                counts,
            } => {
                let again = matches!(self.link, Link::Reconnecting { .. } | Link::Stopped)
                    && self.counts.is_some();
                if again {
                    self.reconnects += 1;
                }
                let link = set(&mut self.link, Link::Live { daemon_version });
                set(&mut self.counts, Some(counts)) || link || again
            }
            // A late answer from a connection that has since dropped is still the newest
            // data; the seq guards against an older read landing after a newer one.
            Update::Counts(counts) => {
                self.counts.as_ref().is_none_or(|c| c.seq <= counts.seq)
                    && set(&mut self.counts, Some(counts))
            }
            // As for counts: an older read never replaces a newer one.
            Update::Summary(summary) => {
                self.summary.as_ref().is_none_or(|c| c.seq <= summary.seq)
                    && set(&mut self.summary, Some(summary))
            }
            Update::Disconnected { error } => {
                let attempt = match &self.link {
                    Link::Reconnecting { attempt, .. } => attempt.saturating_add(1),
                    _ => 1,
                };
                set(&mut self.link, Link::Reconnecting { attempt, error })
            }
            Update::Stopped => set(&mut self.link, Link::Stopped),
            Update::Look(look) => set(&mut self.look, Some(look)),
            Update::Projects(projects) => set(&mut self.projects, projects),
            Update::Setup(setup) => set(&mut self.setup, Some(setup)),
            Update::Finder(finder) => set(&mut self.finder, finder),
            Update::Work(work) => set(&mut self.work, Some(work)),
            Update::Keys { rows, leader } => set(&mut self.keys, Some((rows, leader))),
            Update::Board(board) => {
                self.board.as_ref().is_none_or(|b| b.seq <= board.seq)
                    && set(&mut self.board, Some(board))
            }
            Update::Detail(detail) => {
                // An older read of the same task never replaces a newer one.
                let older = match (&self.detail, &detail) {
                    (Some(Ok(have)), Ok(new)) => have.task.id == new.task.id && have.seq > new.seq,
                    _ => false,
                };
                !older && set(&mut self.detail, Some(detail))
            }
            Update::Approvals(rows) => set(&mut self.approvals, Some(rows)),
            Update::Daemon(daemon) => set(&mut self.daemon, Some(daemon)),
            Update::AdapterTested { code, result } => {
                let Ok(test) = result else {
                    return false;
                };
                self.adapter_tests.retain(|(c, _)| *c != code);
                self.adapter_tests.push((code, test));
                true
            }
            // The window handles them; nothing here reads them.
            Update::TaskCreated(_)
            | Update::ProjectOpened(_)
            | Update::TaskChanged(_)
            | Update::WriterOpened(_)
            | Update::Shells { .. }
            | Update::Decided(_)
            | Update::DecidedList(_)
            | Update::SetupDone(_)
            | Update::Preview { .. }
            | Update::Term(_)
            | Update::Transcript { .. }
            | Update::Feed { .. }
            | Update::Usage { .. }
            | Update::CommitDiff { .. }
            | Update::Intake { .. }
            | Update::TaskDone { .. }
            | Update::TaskRead { .. }
            | Update::Workflow(_)
            | Update::WorkflowDone(..)
            | Update::DryRun(_)
            | Update::SourcePreview(_) => false,
        }
    }

    /// Moves every read's clock on by `ms`: ages ("2m", "now") are counted from takod's clock
    /// at the read, so between reads the app has to move it or they stand still.
    pub(crate) fn tick(&mut self, ms: i64) {
        if let Some(s) = &mut self.summary {
            s.now += ms;
        }
        if let Some(b) = &mut self.board {
            b.now += ms;
        }
        if let Some(Ok(d)) = &mut self.detail {
            d.now += ms;
        }
    }

    /// What the main area shows.
    #[must_use]
    pub(crate) fn screen(&self) -> Screen<'_> {
        match (&self.counts, &self.link) {
            (Some(c), _) if c.projects == 0 && c.total_tasks() == 0 => Screen::Empty,
            (Some(c), _) => Screen::Counts(c),
            (None, Link::Reconnecting { error, .. }) => Screen::Error(error),
            (None, Link::Stopped) => Screen::Stopped,
            (None, _) => Screen::Loading,
        }
    }

    /// The banner over loaded content while the daemon is away.
    #[must_use]
    pub(crate) fn banner(&self) -> Option<String> {
        match (&self.link, &self.counts) {
            (Link::Reconnecting { attempt, .. }, Some(_)) => Some(format!(
                "Lost the connection to takod. Reconnecting (try {attempt})…"
            )),
            (Link::Stopped, Some(_)) => {
                Some("takod is stopped. These counts may be out of date.".into())
            }
            _ => None,
        }
    }
}

/// Puts `new` in `slot`; whether that changed it.
fn set<T: PartialEq>(slot: &mut T, new: T) -> bool {
    if *slot == new {
        return false;
    }
    *slot = new;
    true
}

/// Whether a session with `status` has a running program: the one meaning of "live" for the
/// status bar, the sidebar and the Agents screen, and the same as takod's own count.
#[must_use]
pub(crate) fn session_is_live(status: &str) -> bool {
    matches!(status, "starting" | "running" | "idle" | "waiting_approval")
}

/// Whether an activity entry about `entity_type` can change what the palette finds.
#[must_use]
pub(crate) fn affects_finder(entity_type: &str) -> bool {
    matches!(entity_type, "task" | "agent_session" | "session" | "agent")
}

/// Whether an activity entry about `entity_type` can change the key bindings.
#[must_use]
pub(crate) fn affects_keys(entity_type: &str) -> bool {
    matches!(entity_type, "keybinding" | "setting")
}

/// Whether an activity entry about `entity_type` can change the project list.
#[must_use]
pub(crate) fn affects_projects(entity_type: &str) -> bool {
    matches!(
        entity_type,
        "project" | "workspace" | "agent" | "setting" | "cli_adapter"
    )
}

/// Whether an activity entry about `entity_type` can change [`Counts`], so the connection reads
/// them again.
#[must_use]
pub(crate) fn affects_counts(entity_type: &str) -> bool {
    matches!(
        entity_type,
        "project" | "agent" | "task" | "session" | "approval"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workflow_may_name_the_roles_and_stage_types_that_are_not_archived() {
        let setup = Setup {
            roles: vec![
                serde_json::json!({"code": "developer", "archived_at": null}),
                serde_json::json!({"code": "auditor", "archived_at": 7}),
            ],
            stage_types: vec![serde_json::json!({"code": "spike", "archived_at": null})],
            ..Setup::default()
        };
        assert_eq!(setup.role_codes(), ["developer"]);
        assert_eq!(setup.stage_type_codes(), ["spike"]);
    }

    fn counts(projects: u64, tasks: &[(&str, u64)], seq: i64) -> Counts {
        Counts {
            projects,
            agents: 2,
            tasks: tasks.iter().map(|(s, n)| ((*s).to_owned(), *n)).collect(),
            live_sessions: 0,
            pending_approvals: 0,
            seq,
        }
    }

    fn connected(c: Counts) -> Update {
        Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: c,
        }
    }

    #[test]
    fn starts_loading_and_shows_counts_once_connected() {
        let mut store = Store::default();
        assert_eq!(store.screen(), Screen::Loading);
        assert!(!store.apply(Update::Connecting));
        let c = counts(1, &[("backlog", 1)], 3);
        assert!(store.apply(connected(c.clone())));
        assert_eq!(store.screen(), Screen::Counts(&c));
        assert_eq!(store.banner(), None);
        assert!(matches!(store.link, Link::Live { .. }));
    }

    #[test]
    fn nothing_yet_is_the_empty_state() {
        let mut store = Store::default();
        store.apply(connected(counts(0, &[], 0)));
        assert_eq!(store.screen(), Screen::Empty);
    }

    #[test]
    fn first_connect_failing_is_the_error_state_and_counts_retries() {
        let mut store = Store::default();
        store.apply(Update::Disconnected {
            error: "no takod".into(),
        });
        assert_eq!(store.screen(), Screen::Error("no takod"));
        store.apply(Update::Connecting);
        store.apply(Update::Disconnected {
            error: "still none".into(),
        });
        assert_eq!(
            store.link,
            Link::Reconnecting {
                attempt: 2,
                error: "still none".into()
            }
        );
        assert_eq!(store.banner(), None, "no banner over the error view");
    }

    #[test]
    fn drop_keeps_stale_counts_under_a_banner_then_recovers() {
        let mut store = Store::default();
        store.apply(connected(counts(1, &[("backlog", 1)], 3)));
        store.apply(Update::Disconnected {
            error: "takod closed the connection".into(),
        });
        assert!(store.banner().is_some_and(|b| b.contains("try 1")));
        assert!(matches!(store.screen(), Screen::Counts(_)));
        store.apply(Update::Connecting);
        assert!(matches!(store.link, Link::Reconnecting { .. }));
        let fresh = counts(1, &[("backlog", 2)], 9);
        store.apply(connected(fresh.clone()));
        assert_eq!(store.banner(), None);
        assert_eq!(store.screen(), Screen::Counts(&fresh));
        assert_eq!(store.reconnects, 1);
    }

    #[test]
    fn a_manual_stop_stays_stopped_until_takod_is_back() {
        let mut store = Store::default();
        store.apply(connected(counts(1, &[("backlog", 1)], 3)));
        assert!(store.apply(Update::Stopped));
        assert_eq!(store.link, Link::Stopped);
        assert!(store.banner().is_some_and(|b| b.contains("stopped")));
        assert!(matches!(store.screen(), Screen::Counts(_)));
        // A start shows Connecting only through the link it ends in.
        store.apply(Update::Connecting);
        assert_eq!(store.link, Link::Stopped);
        store.apply(connected(counts(1, &[("backlog", 1)], 4)));
        assert!(matches!(store.link, Link::Live { .. }));
        assert_eq!(store.banner(), None);

        let mut cold = Store::default();
        cold.apply(Update::Stopped);
        assert_eq!(cold.screen(), Screen::Stopped);
    }

    #[test]
    fn look_is_kept() {
        let mut store = Store::default();
        let look = Look {
            themes: vec![serde_json::json!({"name": "x"})],
            choice: Choice::default(),
            native: NativeSettings::default(),
            glass: crate::glass::GlassSettings::default(),
            text: TextSettings::default(),
        };
        assert!(store.apply(Update::Look(look.clone())));
        assert!(!store.apply(Update::Look(look.clone())));
        assert_eq!(store.look, Some(look));
    }

    #[test]
    fn older_counts_never_replace_newer_ones() {
        let mut store = Store::default();
        let newer = counts(1, &[("backlog", 2)], 10);
        store.apply(connected(newer.clone()));
        assert!(!store.apply(Update::Counts(counts(1, &[("backlog", 1)], 7))));
        assert_eq!(store.counts, Some(newer));
        assert!(store.apply(Update::Counts(counts(1, &[("backlog", 3)], 11))));
    }

    #[test]
    fn only_counted_entities_trigger_a_refresh() {
        for e in ["project", "agent", "task", "session", "approval"] {
            assert!(affects_counts(e), "{e}");
        }
        for e in ["message", "setting", "check_run"] {
            assert!(!affects_counts(e), "{e}");
        }
    }

    #[test]
    fn a_session_waiting_on_you_is_live_and_a_failed_one_is_not() {
        for live in ["starting", "running", "idle", "waiting_approval"] {
            assert!(session_is_live(live), "{live}");
        }
        for not in [
            "interrupted",
            "stopped",
            "completed",
            "closed",
            "failed",
            "waiting",
        ] {
            assert!(!session_is_live(not), "{not}");
        }
    }

    #[test]
    fn a_tick_moves_the_clock_ages_are_counted_from() {
        let mut store = Store::default();
        store.tick(60_000);
        store.apply(Update::Summary(Summary {
            seq: 1,
            now: 1_000,
            ..Summary::default()
        }));
        store.apply(Update::Board(Board {
            seq: 1,
            now: 1_000,
            ..Board::default()
        }));
        store.tick(60_000);
        assert_eq!(store.summary.as_ref().map(|s| s.now), Some(61_000));
        assert_eq!(store.board.as_ref().map(|b| b.now), Some(61_000));
        // A fresh read brings takod's own clock back.
        store.apply(Update::Summary(Summary {
            seq: 2,
            now: 70_000,
            ..Summary::default()
        }));
        assert_eq!(store.summary.as_ref().map(|s| s.now), Some(70_000));
    }
}
