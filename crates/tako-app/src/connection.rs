//! The app's link to takod: a background thread with its own tokio runtime that connects (and
//! starts takod if it isn't running), subscribes to the activity topic, reads the dashboard
//! counts, and reports everything as [`Update`]s on a channel the window reads.
//!
//! When the connection drops because takod crashed or was killed, the thread reconnects,
//! starting takod again, with a short back-off between failed tries. When takod was stopped on
//! purpose (the `daemon.stop` call or a stop signal, which leaves a marker file) it stays stopped: the thread waits
//! until takod is started some other way or the user asks the app to start it
//! ([`Control::start`]). It ends once the window side drops the receiver.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::Value;
use tako_client::launch::Launcher;
use tako_client::paths::Paths;
use tako_client::{Client, ClientError};
use tako_proto::approval::{
    Decide, DecideParams, List as ApprovalList, ListParams as ApprovalListParams,
};
use tako_proto::detail::TaskRef;
use tako_proto::methods::{ActivityFilter, Subscribe, SubscribeParams, topics};
use tako_proto::session::{
    AttachResult, DetachParams, InputParams, ResizeParams, SessionAttach, SessionDetach,
    SessionInput, SessionParams, SessionResize, SessionScreen, SessionStop,
};
use tako_proto::setup::{
    ActivityFeed, AdapterCodeParams, AgentCreate, AgentReset, AgentUpdate, CliAdapterCreate,
    CliAdapterReset, CliAdapterTest, CliAdapterUpdate, ConfigExport, Counts, CreateParams,
    DaemonStatus, DaemonStop, DashboardCounts, DashboardSummary, DataBackup, DataDeleteBackup,
    DataRestore, DeleteBackupParams, DisableParams, FeedParams, IdParams, KeybindingDisable,
    KeybindingPreset, KeybindingRebind, KeybindingReset, ListParams, PresetParams, ProjectUpdate,
    RebindParams, RestoreParams, RoleDefaultRemove, RoleDefaultSet, SettingGet, SettingGetParams,
    SettingSet, SettingSetParams, SetupList, TaskBoard, TaskCancel, TaskConfigure,
    TaskConfigureParams, TaskCreate, TaskCreateParams, TaskDetail, TaskIntake, TaskMove,
    TaskMoveParams, TaskPriorityParams, TaskQueueMove, TaskQueueMoveParams, TaskRetry,
    TaskRetryParams, TaskRewrite, TaskRewriteParams, TaskSendBack, TaskSendBackParams,
    TaskSetPriority, TemplateCreate, TemplateDuplicate, TemplateDuplicateParams, TemplatePreview,
    TemplatePreviewParams, TemplateReset, TemplateResetParams, TemplateUpdate, UpdateParams,
    WorkspaceAdd, WorkspaceAddParams,
};
use tako_proto::transcript::{QueryParams as TranscriptParams, Stored, TranscriptQuery};
use tako_proto::usage::{ReportParams, UsageReport};

use crate::components::badge::status_label;
use crate::keys::bindings::Binding;
use crate::store::{
    Finder, Found, Look, Pick, ProjectInfo, SessionRow, Setup, Update, WorkRows, affects_counts,
    affects_finder, affects_keys, affects_projects,
};
use crate::terminal::{Attached, TermEvent, TermRequest};
use crate::theme::Choice;

/// The name the app gives in its hello.
pub(crate) const CLIENT: &str = concat!("tako-app ", env!("CARGO_PKG_VERSION"));

/// How long one request may wait for takod's answer.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Waits between failed tries: the first retry is immediate (a killed daemon is restarted at
/// once), then it backs off.
const BACKOFF_MS: &[u64] = &[0, 250, 500, 1000, 2000];

/// How often a stopped takod is checked for (started from the CLI, or asked for).
const STOPPED_POLL: Duration = Duration::from_millis(300);

/// What the window asks takod for through the connection thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    /// `task.create`, as `tako task new` sends it; answered with [`Update::TaskCreated`].
    CreateTask(TaskCreateParams),
    /// `project.open` of a folder; answered with [`Update::ProjectOpened`].
    OpenProject(String),
    /// The projects and the setup rows again: an agent CLI may be installed by now. Answered
    /// with [`Update::Projects`] and [`Update::Setup`].
    ReadSetup,
    /// `task.set_priority`; answered with [`Update::TaskChanged`].
    SetPriority(TaskPriorityParams),
    /// `task.queue_move`; answered with [`Update::TaskChanged`].
    QueueMove(TaskQueueMoveParams),
    /// `task.intake` of a written task you review; answered with [`Update::Intake`].
    Intake(String),
    /// `task.detail` once, for what a merge on Needs you brings; answered with
    /// [`Update::TaskRead`].
    ReadTask(String),
    /// `task.retry`, with another agent if you picked one; answered with
    /// [`Update::TaskChanged`].
    Retry(TaskRetryParams),
    /// `task.configure` (one setup change); answered with [`Update::TaskChanged`].
    Configure(TaskConfigureParams),
    /// `task.move` (approve, backlog, reject); answered with [`Update::TaskChanged`].
    MoveTask(TaskMoveParams),
    /// `task.send_back`; answered with [`Update::TaskChanged`].
    SendBack(TaskSendBackParams),
    /// `task.cancel` by key; answered with [`Update::TaskChanged`].
    CancelTask(String),
    /// `task.rewrite`; answered with [`Update::WriterOpened`].
    Rewrite(TaskRewriteParams),
    /// `workflow.get`; answered with [`Update::Workflow`].
    WorkflowGet(String),
    /// A workflow builder change; answered with [`Update::WorkflowDone`].
    Workflow(crate::workflows::Call),
    /// `workflow.dry_run` of one profile's graph (none is Balanced); answered with
    /// [`Update::DryRun`].
    WorkflowDryRun(tako_proto::setup::WorkflowDryRunParams),
    /// `stage.action` (retry, skip, reassign, resume); answered with [`Update::TaskChanged`].
    StageAction(tako_proto::detail::StageActionParams),
    /// Watch one task's `task.detail` (sent now and after every event), or stop watching.
    /// Answered with [`Update::Detail`].
    OpenDetail(Option<String>),
    /// `approval.decide`; answered with [`Update::Decided`].
    Decide(DecideParams),
    /// `approval.list` with the decided ones, once; answered with [`Update::DecidedList`].
    DecidedList,
    /// A terminal pane's session call; answered with [`Update::Term`].
    Term(TermRequest),
    /// `shell.list` for a task; answered with [`Update::Shells`].
    Shells(String),
    /// The panes of the Sessions screen in Watch mode: one `transcript.query` each, sent now and
    /// again whenever its session stores entries. An empty list stops them. Each is answered
    /// with [`Update::Transcript`].
    PaneWatch(Vec<TranscriptParams>),
    /// The Activity screen's `activity.feed` (sent now and after every event), or stop.
    /// Answered with [`Update::Feed`].
    Feed(Option<FeedParams>),
    /// The Usage screen's `usage.report` (sent now and after every event), or stop. Answered
    /// with [`Update::Usage`].
    Usage(Option<ReportParams>),
    /// The Dashboard's `usage.report`, once; answered with [`Update::Usage`] too.
    WeekUsage(ReportParams),
    /// The changed lines of a file of a task's commit.
    CommitDiff(tako_proto::detail::CommitDiffParams),
    /// Whether a screen that reads the dashboard's summary is on show. Off it, events don't
    /// re-read the summary; it is read when such a screen comes back. Answered with
    /// [`Update::Summary`] when the one the app has is out of date.
    ShowSummary(bool),
    /// A Projects screen change; answered with [`Update::SetupDone`].
    Setup(SetupCall),
    /// Settings' `template.preview` of a body; answered with [`Update::Preview`].
    Preview(String),
    /// Settings' `daemon.status`; answered with [`Update::Daemon`].
    Daemon,
    /// Settings' `source.preview`; answered with [`Update::SourcePreview`].
    SourcePreview(tako_proto::setup::SourcePreviewParams),
}

/// A Projects screen change, as takod's setup methods take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetupCall {
    /// `project.update`.
    UpdateProject(UpdateParams),
    /// `archive.set`.
    SetArchived(tako_proto::setup::ArchiveSetParams),
    /// `workspace.add`.
    AddWorkspace(WorkspaceAddParams),
    /// `setting.set`.
    SetSetting(SettingSetParams),
    /// `role_default.set`.
    SetRole(CreateParams),
    /// `role_default.remove`.
    RemoveRole(IdParams),
    /// `agent.create`.
    CreateAgent(CreateParams),
    /// `agent.update`.
    UpdateAgent(UpdateParams),
    /// `agent.reset`: a built-in agent as Tako ships it.
    ResetAgent(IdParams),
    /// `role.create`.
    CreateRole(CreateParams),
    /// `role.update`.
    UpdateRole(UpdateParams),
    /// `role.archive`.
    ArchiveRole(IdParams),
    /// `stage_type.create`.
    CreateStageType(CreateParams),
    /// `stage_type.update`.
    UpdateStageType(UpdateParams),
    /// `stage_type.archive`.
    ArchiveStageType(IdParams),
    /// `template.create`.
    CreateTemplate(CreateParams),
    /// `template.update`.
    UpdateTemplate(UpdateParams),
    /// `template.duplicate`.
    DuplicateTemplate(TemplateDuplicateParams),
    /// `template.reset`.
    ResetTemplate(TemplateResetParams),
    /// `cli_adapter.create`.
    CreateAdapter(CreateParams),
    /// `cli_adapter.update`.
    UpdateAdapter(UpdateParams),
    /// `cli_adapter.reset`.
    ResetAdapter(AdapterCodeParams),
    /// `cli_adapter.test`: the toast says what the program answered.
    TestAdapter(AdapterCodeParams),
    /// `keybinding.rebind`.
    Rebind(RebindParams),
    /// `keybinding.disable`.
    DisableKey(DisableParams),
    /// `keybinding.reset`.
    ResetKey(IdParams),
    /// `keybinding.preset`.
    KeyPreset(PresetParams),
    /// `data.backup`.
    Backup,
    /// `data.restore`.
    Restore(RestoreParams),
    /// `data.delete_backup`.
    DeleteBackup(DeleteBackupParams),
    /// `config.export`, written to the path.
    Export(String),
    /// `daemon.stop`; with [`Control::restart`] the thread starts takod again.
    StopDaemon,
    /// `task_type.create`.
    CreateType(CreateParams),
    /// `task_type.update`.
    UpdateType(UpdateParams),
    /// `source.create`.
    CreateSource(CreateParams),
    /// `source.update`.
    UpdateSource(UpdateParams),
    /// `source.archive`.
    ArchiveSource(IdParams),
    /// `workflow_mapping.set`.
    SetMapping(tako_proto::setup::MappingSetParams),
    /// `workflow_mapping.remove`.
    RemoveMapping(IdParams),
    /// `workspace.update`.
    UpdateWorkspace(UpdateParams),
    /// Several calls in order, as one save; stops at the first refusal.
    Batch(Vec<SetupCall>),
}

/// The window side's handle on the connection thread.
#[derive(Debug, Clone)]
pub(crate) struct Control {
    start: Arc<AtomicBool>,
    restart: Arc<AtomicBool>,
    requests: UnboundedSender<Request>,
    /// Pane calls, which have a connection of their own; none in tests, where they arrive with
    /// the other requests.
    terminals: Option<UnboundedSender<TermRequest>>,
}

impl Control {
    /// Asks the thread to start takod after a manual stop.
    pub(crate) fn start(&self) {
        self.start.store(true, Ordering::SeqCst);
    }

    /// Stops takod and starts it again; false when the thread has gone.
    pub(crate) fn restart(&self) -> bool {
        self.restart.store(true, Ordering::SeqCst);
        self.send(Request::Setup(SetupCall::StopDaemon))
    }

    /// Sends `request` to takod once connected; false when the thread has gone.
    pub(crate) fn send(&self, request: Request) -> bool {
        match (request, &self.terminals) {
            (Request::Term(call), Some(terminals)) => terminals.unbounded_send(call).is_ok(),
            // A hint about what is on show, not something a test's screen asked for: tests
            // read the requests a key or a click sent, in order.
            (Request::ShowSummary(_), None) => true,
            (request, _) => self.requests.unbounded_send(request).is_ok(),
        }
    }

    /// A control with no thread behind it; its requests arrive on the receiver.
    #[cfg(test)]
    pub(crate) fn for_test() -> (Self, futures::channel::mpsc::UnboundedReceiver<Request>) {
        let (requests, rx) = futures::channel::mpsc::unbounded();
        let start = Arc::new(AtomicBool::new(false));
        let restart = Arc::new(AtomicBool::new(false));
        (
            Self {
                start,
                restart,
                requests,
                terminals: None,
            },
            rx,
        )
    }
}

/// Starts the connection thread; its updates arrive on the returned receiver.
///
/// # Errors
///
/// When the OS refuses a thread.
pub(crate) fn spawn(
    paths: Paths,
    launcher: Launcher,
) -> std::io::Result<(UnboundedReceiver<Update>, Control)> {
    let (tx, rx) = unbounded();
    let (requests, mut asked) = unbounded();
    let (terminals, mut calls) = unbounded();
    let control = Control {
        start: Arc::default(),
        restart: Arc::default(),
        requests,
        terminals: Some(terminals),
    };
    let thread_control = control.clone();
    std::thread::Builder::new()
        .name("tako-connection".into())
        .spawn(move || {
            run(
                &paths,
                &launcher,
                &tx,
                &thread_control,
                &mut asked,
                &mut calls,
            )
        })?;
    Ok((rx, control))
}

fn run(
    paths: &Paths,
    launcher: &Launcher,
    tx: &UnboundedSender<Update>,
    control: &Control,
    asked: &mut UnboundedReceiver<Request>,
    calls: &mut UnboundedReceiver<TermRequest>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _gone = tx.unbounded_send(Update::Disconnected {
                error: format!("can't start the connection runtime: {e}"),
            });
            return;
        }
    };
    runtime.block_on(async {
        let mut failures = 0usize;
        // The task the detail screen shows, the Watch pages' queries and the Activity screen's
        // feed, kept across reconnects.
        let mut watched = None;
        let mut panes = Vec::new();
        let mut feed = None;
        let mut usage = None;
        let mut summary = true;
        loop {
            if tx.unbounded_send(Update::Connecting).is_err() {
                return;
            }
            let (was_live, error) = session(
                paths,
                launcher,
                tx,
                asked,
                calls,
                &mut watched,
                &mut panes,
                &mut feed,
                &mut usage,
                &mut summary,
            )
            .await;
            if was_live {
                failures = 0;
                // takod writes the marker before it closes its socket, so it is there by now
                // when the stop was on purpose; a crash or a kill leaves none.
                if paths.stopped_marker().exists() && control.restart.swap(false, Ordering::SeqCst)
                {
                    tracing::info!("takod was stopped to restart; starting it again");
                    let _gone = std::fs::remove_file(paths.stopped_marker());
                    continue;
                }
                if paths.stopped_marker().exists() {
                    tracing::info!("takod was stopped; leaving it stopped");
                    if tx.unbounded_send(Update::Stopped).is_err() {
                        return;
                    }
                    if !wait_while_stopped(paths, tx, control).await {
                        return;
                    }
                    continue;
                }
            }
            tracing::info!(%error, "takod connection lost");
            if tx.unbounded_send(Update::Disconnected { error }).is_err() {
                return;
            }
            let wait = BACKOFF_MS[failures.min(BACKOFF_MS.len() - 1)];
            failures += 1;
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
    });
}

/// Waits until takod was started elsewhere (its marker is gone) or the user asked for a start;
/// false once the window has gone.
async fn wait_while_stopped(
    paths: &Paths,
    tx: &UnboundedSender<Update>,
    control: &Control,
) -> bool {
    control.start.store(false, Ordering::SeqCst);
    loop {
        if tx.is_closed() {
            return false;
        }
        if control.start.swap(false, Ordering::SeqCst) || !paths.stopped_marker().exists() {
            return true;
        }
        tokio::time::sleep(STOPPED_POLL).await;
    }
}

/// One connection, until it fails: whether it got live, and why it ended.
// Each live query is its own piece of state kept across reconnects.
#[allow(clippy::too_many_arguments)]
async fn session(
    paths: &Paths,
    launcher: &Launcher,
    tx: &UnboundedSender<Update>,
    asked: &mut UnboundedReceiver<Request>,
    calls: &mut UnboundedReceiver<TermRequest>,
    watched: &mut Option<String>,
    panes: &mut Vec<TranscriptParams>,
    feed: &mut Option<FeedParams>,
    usage: &mut Option<ReportParams>,
    summary: &mut bool,
) -> (bool, String) {
    let (client, hello) = match launcher.connect_or_start(paths, CLIENT).await {
        Ok(ok) => ok,
        Err(e) => return (false, e.to_string()),
    };
    // Terminals have a connection of their own: every event makes the first one read the board,
    // the dashboard and more again, and a key or its echo must not wait for that.
    let (terminals, _) = match launcher.connect_or_start(paths, CLIENT).await {
        Ok(ok) => ok,
        Err(e) => return (false, e.to_string()),
    };
    tokio::select! {
        ended = serve(client, hello, tx, asked, watched, panes, feed, usage, summary) => ended,
        error = serve_terminals(terminals, tx, calls) => (true, error),
    }
}

/// Answers the panes' calls in order and passes on their grid streams, until the connection
/// fails: why it did.
async fn serve_terminals(
    mut client: Client,
    tx: &UnboundedSender<Update>,
    calls: &mut UnboundedReceiver<TermRequest>,
) -> String {
    client.set_call_timeout(Some(CALL_TIMEOUT));
    loop {
        let event = tokio::select! {
            biased;
            call = calls.next() => match call {
                Some(call) => term(&mut client, call).await,
                None => return "the window closed".into(),
            },
            // Cancel safe, as in `serve`.
            event = client.next_event() => match event {
                Ok(e) if e.topic == tako_proto::session::topics::GRID => grid_event(e),
                Ok(_) => continue,
                Err(e) => return e.to_string(),
            },
        };
        if tx.unbounded_send(Update::Term(event)).is_err() {
            return "the window closed".into();
        }
    }
}

/// Everything but the terminals, until the connection fails: whether it got live, and why it
/// ended.
// Each live query is its own piece of state kept across reconnects.
#[allow(clippy::too_many_arguments)]
async fn serve(
    mut client: Client,
    hello: tako_proto::methods::HelloResult,
    tx: &UnboundedSender<Update>,
    asked: &mut UnboundedReceiver<Request>,
    watched: &mut Option<String>,
    panes: &mut Vec<TranscriptParams>,
    feed: &mut Option<FeedParams>,
    usage: &mut Option<ReportParams>,
    summary: &mut bool,
) -> (bool, String) {
    // Requests are answered one at a time, so one call takod never answers would hold every
    // later click and key behind it until the app restarts. Past the limit it is that
    // request's error (a toast, a form error) and the next request goes out.
    client.set_call_timeout(Some(CALL_TIMEOUT));
    let subscribed = client
        .call::<Subscribe>(&SubscribeParams {
            topic: topics::ACTIVITY.into(),
            filter: ActivityFilter::default(),
        })
        .await;
    if let Err(e) = subscribed {
        return (false, e.to_string());
    }
    let subscribed = client
        .call::<Subscribe>(&SubscribeParams {
            topic: topics::TRANSCRIPT.into(),
            filter: ActivityFilter::default(),
        })
        .await;
    if let Err(e) = subscribed {
        return (false, e.to_string());
    }
    // Counted after subscribing, so a change between the two shows up as an event.
    let counts = match read_counts(&mut client).await {
        Ok(c) => c,
        Err(e) => return (false, e.to_string()),
    };
    let connected = Update::Connected {
        daemon_version: hello.daemon_version,
        counts,
    };
    if tx.unbounded_send(connected).is_err() {
        return (true, "the window closed".into());
    }
    // The task, session and agent rows the finder is built from, each read again only when an
    // event is about it.
    let mut lists = Lists::default();
    // The app's summary is older than the last event (no screen showed it then).
    let mut summary_stale = false;
    // When the feed is read again for the tool calls agents made since.
    let mut feed_due: Option<tokio::time::Instant> = None;
    if !send_summary(&mut client, tx).await
        || !send_board(&mut client, tx).await
        || !send_look(&mut client, tx).await
        || !send_projects(&mut client, tx).await
        || !send_finder(&mut client, tx, &mut lists, Lists::ALL).await
        || !send_keys(&mut client, tx).await
        || !send_approvals(&mut client, tx).await
        || !send_detail(&mut client, tx, watched.as_deref()).await
        || !send_panes(&mut client, tx, panes, None).await
        || !send_feed(&mut client, tx, feed.as_ref()).await
        || !send_usage(&mut client, tx, usage.as_ref()).await
    {
        return (true, "the window closed".into());
    }
    loop {
        // Reading an event is cancel safe: a socket read that loses the race consumes nothing.
        let event = tokio::select! {
            biased;
            request = asked.next() => {
                let Some(request) = request else {
                    return (true, "the window closed".into());
                };
                if let Request::OpenDetail(task) = request {
                    *watched = task;
                    if !send_detail(&mut client, tx, watched.as_deref()).await {
                        return (true, "the window closed".into());
                    }
                    continue;
                }
                if let Request::Feed(params) = request {
                    *feed = params;
                    feed_due = None;
                    if !send_feed(&mut client, tx, feed.as_ref()).await {
                        return (true, "the window closed".into());
                    }
                    continue;
                }
                if let Request::Usage(params) = request {
                    *usage = params;
                    if !send_usage(&mut client, tx, usage.as_ref()).await {
                        return (true, "the window closed".into());
                    }
                    continue;
                }
                if let Request::ShowSummary(shown) = request {
                    *summary = shown;
                    if shown && std::mem::take(&mut summary_stale)
                        && !send_summary(&mut client, tx).await
                    {
                        return (true, "the window closed".into());
                    }
                    continue;
                }
                if let Request::PaneWatch(queries) = request {
                    // Only the ones that are new are asked now; the rest have their answer.
                    let had = std::mem::replace(panes, queries);
                    let new: Vec<TranscriptParams> =
                        panes.iter().filter(|q| !had.contains(q)).cloned().collect();
                    if !send_panes(&mut client, tx, &new, None).await {
                        return (true, "the window closed".into());
                    }
                    continue;
                }
                if !answer(&mut client, request, tx).await {
                    return (true, "the window closed".into());
                }
                continue;
            }
            () = tokio::time::sleep_until(feed_due.unwrap_or_else(tokio::time::Instant::now)),
                if feed_due.is_some() =>
            {
                feed_due = None;
                if !send_feed(&mut client, tx, feed.as_ref()).await {
                    return (true, "the window closed".into());
                }
                continue;
            }
            event = client.next_event() => match event {
                Ok(e) => e,
                Err(e) => return (true, e.to_string()),
            },
        };
        // A burst (ten tasks moved at once, an agent writing its transcript) is read once, not
        // once per event: each event would otherwise re-read the board and the dashboard.
        let mut dirty = Dirty::default();
        let mut stored = Vec::new();
        let mut done = Vec::new();
        stored.extend(stored_in(&event));
        done.extend(done_in(&event));
        dirty.add(event);
        let burst = tokio::time::Instant::now();
        while burst.elapsed() < BURST_MAX {
            // Cancel safe, as above.
            match tokio::time::timeout(BURST_GAP, client.next_event()).await {
                Ok(Ok(e)) => {
                    stored.extend(stored_in(&e));
                    done.extend(done_in(&e));
                    dirty.add(e);
                }
                Ok(Err(e)) => return (true, e.to_string()),
                Err(_) => break,
            }
        }
        for (key, title) in done {
            if tx.unbounded_send(Update::TaskDone { key, title }).is_err() {
                return (true, "the window closed".into());
            }
        }
        // Agents write all the time: their tool calls wait a little, to be read together.
        if dirty.activity {
            feed_due = None;
        } else if !stored.is_empty() && feed.as_ref().is_some_and(|p| p.tools) {
            feed_due.get_or_insert_with(|| tokio::time::Instant::now() + TOOLS_GAP);
        }
        if !stored.is_empty() && !send_panes(&mut client, tx, panes, Some(&stored)).await {
            return (true, "the window closed".into());
        }
        if dirty.look && !send_look(&mut client, tx).await {
            return (true, "the window closed".into());
        }
        if dirty.projects && !send_projects(&mut client, tx).await {
            return (true, "the window closed".into());
        }
        if dirty.lists != Lists::NONE
            && !send_finder(&mut client, tx, &mut lists, dirty.lists).await
        {
            return (true, "the window closed".into());
        }
        if dirty.keys && !send_keys(&mut client, tx).await {
            return (true, "the window closed".into());
        }
        // Every entry shows in the dashboard's activity list, so any event re-reads it.
        // The summary is read for the screens that show it; off them it waits for one.
        summary_stale |= dirty.activity && !*summary;
        if dirty.activity
            && ((*summary && !send_summary(&mut client, tx).await)
                || !send_board(&mut client, tx).await
                || !send_approvals(&mut client, tx).await
                || !send_detail(&mut client, tx, watched.as_deref()).await
                || !send_feed(&mut client, tx, feed.as_ref()).await)
        {
            return (true, "the window closed".into());
        }
        // New tokens change Usage, and so may any event.
        if !send_usage(&mut client, tx, usage.as_ref()).await {
            return (true, "the window closed".into());
        }
        if !dirty.counts {
            continue;
        }
        match read_counts(&mut client).await {
            Ok(c) => {
                if tx.unbounded_send(Update::Counts(c)).is_err() {
                    return (true, "the window closed".into());
                }
            }
            Err(e) => return (true, e.to_string()),
        }
    }
}

/// How long the connection waits for one more event before it reads what a burst changed, and
/// the longest it puts those reads off while events keep coming.
const BURST_GAP: Duration = Duration::from_millis(10);
const BURST_MAX: Duration = Duration::from_millis(60);

/// How often at most the Activity screen's tool calls are read again while agents work.
const TOOLS_GAP: Duration = Duration::from_secs(2);

/// What a burst of events made stale.
#[derive(Debug, Default, PartialEq, Eq)]
struct Dirty {
    /// An activity entry came: the dashboard, the board, approvals, the open task, the feed.
    activity: bool,
    look: bool,
    projects: bool,
    /// Which of the finder's lists changed: tasks, sessions, agents.
    lists: [bool; 3],
    keys: bool,
    counts: bool,
}

impl Dirty {
    fn add(&mut self, event: tako_proto::methods::EventParams) {
        // New transcript entries matter only to the pages that read their session, and those
        // are asked for by session (`stored_in`).
        if event.topic == topics::TRANSCRIPT {
            return;
        }
        self.activity = true;
        self.look |= changes_look(&event.data);
        self.projects |= changes_projects(&event.data);
        let about = event.data.get("entity_type").and_then(Value::as_str);
        if event.data.get("lagged").is_some() {
            self.lists = Lists::ALL;
        }
        if let Some(about) = about.filter(|a| affects_finder(a)) {
            let list = match about {
                "task" => 0,
                "agent" => 2,
                _ => 1,
            };
            self.lists[list] = true;
        }
        self.keys |= changes(&event.data, affects_keys);
        self.counts |= needs_recount(&event.data);
    }
}

/// `text` for a call that went well, else why it didn't.
fn said<E: std::fmt::Display>(out: Result<Value, E>, text: String) -> Result<String, String> {
    out.map(|_| text).map_err(|e| e.to_string())
}

/// Sends `request` and its answer back; false once the window has gone. A refusal or a lost
/// connection is the answer's error.
async fn answer(client: &mut Client, request: Request, tx: &UnboundedSender<Update>) -> bool {
    let update = match request {
        Request::WeekUsage(params) => return send_usage(client, tx, Some(&params)).await,
        Request::CreateTask(params) => {
            let out = client.call::<TaskCreate>(&params).await;
            Update::TaskCreated(out.map_err(|e| e.to_string()).map(|row| {
                row.get("key")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            }))
        }
        Request::OpenProject(path) => {
            let out = client
                .call::<tako_proto::setup::ProjectOpen>(&tako_proto::setup::ProjectOpenParams {
                    path,
                })
                .await;
            Update::ProjectOpened(out.map(Box::new).map_err(|e| match e {
                ClientError::Rpc(e) => e.message,
                e => e.to_string(),
            }))
        }
        Request::ReadSetup => return send_projects(client, tx).await,
        Request::SetPriority(params) => {
            let out = client.call::<TaskSetPriority>(&params).await;
            Update::TaskChanged(out.map_err(|e| e.to_string()).map(|row| {
                format!(
                    "{} is now P{}",
                    row.get("key").and_then(Value::as_str).unwrap_or_default(),
                    params.priority
                )
            }))
        }
        Request::QueueMove(params) => {
            let out = client.call::<TaskQueueMove>(&params).await;
            Update::TaskChanged(out.map_err(|e| e.to_string()).map(|row| {
                format!(
                    "{} moved in the queue (P{})",
                    row.get("key").and_then(Value::as_str).unwrap_or_default(),
                    row.get("priority")
                        .and_then(Value::as_u64)
                        .unwrap_or_default()
                )
            }))
        }
        Request::Intake(id) => Update::Intake {
            result: client
                .call::<TaskIntake>(&IdParams { id: id.clone() })
                .await
                .map(Box::new)
                .map_err(|e| e.to_string()),
            id,
        },
        Request::ReadTask(key) => Update::TaskRead {
            result: client
                .call::<TaskDetail>(&TaskRef { task: key.clone() })
                .await
                .map(Box::new)
                .map_err(|e| e.to_string()),
            key,
        },
        Request::Retry(params) => {
            let out = client.call::<TaskRetry>(&params).await;
            Update::TaskChanged(out.map_err(|e| e.to_string()).map(|row| {
                let text = |k: &str| row.get(k).and_then(Value::as_str);
                let key = text("key").unwrap_or_default();
                match text("agent") {
                    Some(agent) => format!("{agent} takes over {key}"),
                    None => format!("Trying {key} again"),
                }
            }))
        }
        Request::Configure(params) => {
            let out = client.call::<TaskConfigure>(&params).await;
            Update::TaskChanged(out.map_err(|e| e.to_string()).map(|row| {
                let key = row.get("key").and_then(Value::as_str).unwrap_or_default();
                let what = match (params.field.as_str(), params.value.is_null()) {
                    ("autonomy", true) => "asks you as its project does".to_owned(),
                    ("autonomy", false) => {
                        crate::detail::act::says(params.value.as_str().unwrap_or_default())
                    }
                    ("workflow", true) => "workflow reset to inherited".to_owned(),
                    (field, true) => format!("{} back to intake's", field.replace('_', " ")),
                    (field, false) => format!("{} saved", field.replace('_', " ")),
                };
                format!("{key}: {what}")
            }))
        }
        Request::WorkflowGet(id) => Update::Workflow(
            client
                .call::<tako_proto::setup::WorkflowGet>(&IdParams { id })
                .await
                .map(Box::new)
                .map_err(|e| e.to_string()),
        ),
        Request::WorkflowDryRun(p) => Update::DryRun(
            client
                .call::<tako_proto::setup::WorkflowDryRun>(&p)
                .await
                .map_err(|e| e.to_string()),
        ),
        Request::Workflow(call) => {
            use crate::workflows::Call;
            let id_of = |v: &Value, fallback: &str| {
                v.get("id")
                    .and_then(Value::as_str)
                    .unwrap_or(fallback)
                    .to_owned()
            };
            let name_of = |v: &Value| {
                v.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("The workflow")
                    .to_owned()
            };
            let what = call.done();
            let out = match call {
                Call::Save(p) => client
                    .call::<tako_proto::setup::WorkflowSave>(&p)
                    .await
                    .map(|v| (id_of(&v, &p.id), String::new())),
                Call::Publish(id) => client
                    .call::<tako_proto::setup::WorkflowPublish>(&IdParams { id: id.clone() })
                    .await
                    .map(|v| {
                        let n = v.get("version").and_then(Value::as_u64).unwrap_or(0);
                        (
                            id_of(&v, &id),
                            format!("{} v{n} published: new runs use it", name_of(&v)),
                        )
                    }),
                Call::Discard(id) => client
                    .call::<tako_proto::setup::WorkflowDiscard>(&IdParams { id: id.clone() })
                    .await
                    .map(|v| {
                        (
                            id_of(&v, &id),
                            format!("Dropped the draft of {}", name_of(&v)),
                        )
                    }),
                Call::Duplicate(p) => client
                    .call::<tako_proto::setup::WorkflowDuplicate>(&p)
                    .await
                    .map(|v| {
                        (
                            id_of(&v, &p.id),
                            format!("Made {}: a draft to edit", name_of(&v)),
                        )
                    }),
            };
            Update::WorkflowDone(what, out.map_err(|e| e.to_string()))
        }
        Request::StageAction(params) => {
            let out = client.call::<tako_proto::setup::StageAction>(&params).await;
            Update::TaskChanged(out.map_err(|e| e.to_string()).map(|row| {
                let stage = row.get("stage").and_then(Value::as_str).unwrap_or_default();
                match params.action.as_str() {
                    "retry" => format!("Retrying {stage}"),
                    "skip" => format!("Skipped {stage}"),
                    "reassign" => format!(
                        "{stage} goes to {}",
                        row.get("agent")
                            .and_then(Value::as_str)
                            .unwrap_or("the new agent")
                    ),
                    _ => format!("Resumed at {stage}"),
                }
            }))
        }
        Request::MoveTask(params) => {
            let out = client.call::<TaskMove>(&params).await;
            Update::TaskChanged(out.map_err(|e| e.to_string()).map(|row| {
                let key = row.get("key").and_then(Value::as_str).unwrap_or_default();
                let to = row
                    .get("lifecycle")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                format!("{key} moved to {}", crate::live::state_title(to))
            }))
        }
        Request::SendBack(params) => {
            let out = client.call::<TaskSendBack>(&params).await;
            Update::TaskChanged(said(out, format!("Sent {} back to work", params.id)))
        }
        Request::CancelTask(id) => {
            let out = client
                .call::<TaskCancel>(&IdParams { id: id.clone() })
                .await;
            Update::TaskChanged(said(out, format!("Cancelled {id}: it is in Archived")))
        }
        Request::Rewrite(params) => {
            let out = client.call::<TaskRewrite>(&params).await;
            Update::WriterOpened(out.map_err(|e| e.to_string()).map(|row| {
                let text = |name| row[name].as_str().unwrap_or_default().to_owned();
                crate::rewrite::Writer {
                    key: text("key"),
                    session: text("session"),
                    handle: text("handle"),
                }
            }))
        }
        Request::Decide(params) => {
            let out = client.call::<Decide>(&params).await;
            Update::Decided(out.map_err(|e| e.to_string()))
        }
        Request::DecidedList => Update::DecidedList(
            client
                .call::<ApprovalList>(&ApprovalListParams { all: true })
                .await
                .map_err(|e| e.to_string()),
        ),
        Request::Setup(SetupCall::TestAdapter(p)) => Update::AdapterTested {
            result: client
                .call::<CliAdapterTest>(&p)
                .await
                .map_err(|e| e.to_string()),
            code: p.code,
        },
        Request::Setup(call) => Update::SetupDone(setup_call(client, call).await),
        Request::SourcePreview(p) => Update::SourcePreview(
            client
                .call::<tako_proto::setup::SourcePreview>(&p)
                .await
                .map_err(|e| e.to_string()),
        ),
        Request::Daemon => Update::Daemon(
            client
                .call::<DaemonStatus>(&())
                .await
                .map(Box::new)
                .map_err(|e| e.to_string()),
        ),
        Request::Preview(body) => {
            let out = client
                .call::<TemplatePreview>(&TemplatePreviewParams { body: body.clone() })
                .await;
            Update::Preview {
                body,
                result: out.map_err(|e| e.to_string()),
            }
        }
        Request::CommitDiff(params) => {
            let out = client
                .call::<tako_proto::setup::TaskCommitDiff>(&params)
                .await;
            Update::CommitDiff {
                params,
                result: out.map_err(|e| match e {
                    ClientError::Rpc(e) => e.message,
                    e => e.to_string(),
                }),
            }
        }
        Request::Shells(task) => {
            let out = client
                .call::<tako_proto::session::ShellList>(&tako_proto::detail::TaskRef {
                    task: task.clone(),
                })
                .await;
            Update::Shells {
                task,
                result: out.map_err(|e| e.to_string()),
            }
        }
        // Handled by the loop, which keeps the watched task and query, or by the terminals'
        // own connection.
        Request::Term(_)
        | Request::OpenDetail(_)
        | Request::PaneWatch(_)
        | Request::Feed(_)
        | Request::Usage(_)
        | Request::ShowSummary(_) => {
            return true;
        }
    };
    tx.unbounded_send(update).is_ok()
}

/// Makes a Projects screen change; answers what changed, as one line for a toast.
async fn setup_call(client: &mut Client, call: SetupCall) -> Result<String, String> {
    let SetupCall::Batch(calls) = call else {
        return one_call(client, call).await;
    };
    let mut last = String::new();
    for c in calls {
        last = one_call(client, c).await?;
    }
    Ok(last)
}

async fn one_call(client: &mut Client, call: SetupCall) -> Result<String, String> {
    use tako_proto::setup as m;
    let text = |row: &Value, k: &str| {
        row.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let out = match call {
        SetupCall::UpdateProject(p) => client
            .call::<ProjectUpdate>(&p)
            .await
            .map(|r| format!("{} saved", text(&r, "name"))),
        SetupCall::SetArchived(p) => client.call::<m::ArchiveSet>(&p).await.map(|r| {
            let what = if p.archived {
                "archived"
            } else {
                "un-archived"
            };
            format!("{} {what}", text(&r, "name"))
        }),
        SetupCall::AddWorkspace(p) => client.call::<WorkspaceAdd>(&p).await.map(|r| {
            format!(
                "{} added on {}",
                text(&r, "short_code"),
                text(&r, "default_branch")
            )
        }),
        SetupCall::SetSetting(p) => client.call::<SettingSet>(&p).await.map(|_| {
            match crate::settings::model::title_of(&p.key) {
                Some(title) => format!("Saved: {title}"),
                None => format!("{} saved", p.key),
            }
        }),
        SetupCall::SetRole(p) => client
            .call::<RoleDefaultSet>(&p)
            .await
            .map(|_| "Default agents saved".to_owned()),
        SetupCall::RemoveRole(p) => client
            .call::<RoleDefaultRemove>(&p)
            .await
            .map(|_| "Default agents saved".to_owned()),
        SetupCall::CreateAgent(p) => client
            .call::<AgentCreate>(&p)
            .await
            .map(|r| format!("{} joined the roster", text(&r, "name"))),
        SetupCall::UpdateAgent(p) => client
            .call::<AgentUpdate>(&p)
            .await
            .map(|r| format!("{} saved", text(&r, "name"))),
        SetupCall::ResetAgent(p) => client
            .call::<AgentReset>(&p)
            .await
            .map(|r| format!("{} is back as built in", text(&r, "name"))),
        SetupCall::CreateRole(p) => client
            .call::<tako_proto::setup::RoleCreate>(&p)
            .await
            .map(|r| format!("Role {} created", text(&r, "name"))),
        SetupCall::UpdateRole(p) => client
            .call::<tako_proto::setup::RoleUpdate>(&p)
            .await
            .map(|r| format!("Role {} saved", text(&r, "name"))),
        SetupCall::ArchiveRole(p) => client
            .call::<tako_proto::setup::RoleArchive>(&p)
            .await
            .map(|r| format!("Role {} archived", text(&r, "name"))),
        SetupCall::CreateStageType(p) => client
            .call::<tako_proto::setup::StageTypeCreate>(&p)
            .await
            .map(|r| format!("Stage type {} created", text(&r, "name"))),
        SetupCall::UpdateStageType(p) => client
            .call::<tako_proto::setup::StageTypeUpdate>(&p)
            .await
            .map(|r| format!("Stage type {} saved", text(&r, "name"))),
        SetupCall::ArchiveStageType(p) => client
            .call::<tako_proto::setup::StageTypeArchive>(&p)
            .await
            .map(|r| format!("Stage type {} archived", text(&r, "name"))),
        SetupCall::CreateTemplate(p) => client
            .call::<TemplateCreate>(&p)
            .await
            .map(|r| format!("{} template created", text(&r, "name"))),
        SetupCall::UpdateTemplate(p) => client
            .call::<TemplateUpdate>(&p)
            .await
            .map(|r| format!("{} template saved", text(&r, "name"))),
        SetupCall::DuplicateTemplate(p) => client
            .call::<TemplateDuplicate>(&p)
            .await
            .map(|r| format!("{} template created", text(&r, "name"))),
        SetupCall::ResetTemplate(p) => client
            .call::<TemplateReset>(&p)
            .await
            .map(|r| format!("{} template reset", text(&r, "name"))),
        SetupCall::CreateAdapter(p) => client
            .call::<CliAdapterCreate>(&p)
            .await
            .map(|r| format!("{} CLI added", text(&r, "name"))),
        SetupCall::UpdateAdapter(p) => client
            .call::<CliAdapterUpdate>(&p)
            .await
            .map(|r| format!("{} CLI saved", text(&r, "name"))),
        SetupCall::ResetAdapter(p) => client
            .call::<CliAdapterReset>(&p)
            .await
            .map(|r| format!("{} CLI reset", text(&r, "name"))),
        // Normally answered with [`Update::AdapterTested`] before it gets here.
        SetupCall::TestAdapter(p) => client
            .call::<CliAdapterTest>(&p)
            .await
            .map(|r| format!("{}: {}", r.program, r.output)),
        SetupCall::Rebind(p) => client
            .call::<KeybindingRebind>(&p)
            .await
            .map(|_| format!("Bound to {}", p.keys)),
        SetupCall::DisableKey(p) => client.call::<KeybindingDisable>(&p).await.map(|_| {
            if p.disabled {
                "Keybinding turned off"
            } else {
                "Keybinding turned on"
            }
            .to_owned()
        }),
        SetupCall::ResetKey(p) => client
            .call::<KeybindingReset>(&p)
            .await
            .map(|_| "Keybinding reset".to_owned()),
        SetupCall::KeyPreset(p) => client
            .call::<KeybindingPreset>(&p)
            .await
            .map(|_| format!("{} keys on", p.preset)),
        SetupCall::Backup => client
            .call::<DataBackup>(&())
            .await
            .map(|b| format!("Backed up to {}", b.name)),
        SetupCall::Restore(p) => client
            .call::<DataRestore>(&p)
            .await
            .map(|b| format!("Restored {}; restart takod to reload it", b.name)),
        SetupCall::DeleteBackup(p) => client
            .call::<DataDeleteBackup>(&p)
            .await
            .map(|b| format!("Deleted {}", b.name)),
        SetupCall::Export(path) => match client.call::<ConfigExport>(&()).await {
            Ok(toml) => {
                return std::fs::write(&path, toml)
                    .map(|()| format!("Exported to {path}"))
                    .map_err(|e| format!("can't write {path}: {e}"));
            }
            Err(e) => Err(e),
        },
        SetupCall::StopDaemon => client
            .call::<DaemonStop>(&())
            .await
            .map(|_| "Restarting takod…".to_owned()),
        SetupCall::CreateType(p) => client
            .call::<m::TaskTypeCreate>(&p)
            .await
            .map(|r| format!("{} task type added", text(&r, "name"))),
        SetupCall::UpdateType(p) => client
            .call::<m::TaskTypeUpdate>(&p)
            .await
            .map(|r| format!("{} saved", text(&r, "name"))),
        SetupCall::CreateSource(p) => client
            .call::<m::SourceCreate>(&p)
            .await
            .map(|r| format!("{} source added · it syncs shortly", text(&r, "name"))),
        SetupCall::UpdateSource(p) => client
            .call::<m::SourceUpdate>(&p)
            .await
            .map(|r| format!("{} saved", text(&r, "name"))),
        SetupCall::ArchiveSource(p) => client
            .call::<m::SourceArchive>(&p)
            .await
            .map(|r| format!("{} archived · its tasks stay", text(&r, "name"))),
        SetupCall::SetMapping(p) => client
            .call::<m::WorkflowMappingSet>(&p)
            .await
            .map(|_| "Workflow set".to_owned()),
        SetupCall::RemoveMapping(p) => client
            .call::<m::WorkflowMappingRemove>(&p)
            .await
            .map(|_| "Back to the inherited workflow".to_owned()),
        SetupCall::UpdateWorkspace(p) => client
            .call::<m::WorkspaceUpdate>(&p)
            .await
            .map(|r| format!("{} saved", text(&r, "name"))),
        SetupCall::Batch(_) => return Err("a batch can't hold another batch".to_owned()),
    };
    out.map_err(|e| e.to_string())
}

/// Reads the watched task's detail and sends it; false once the window has gone. With no
/// watched task it sends nothing. A refusal (the task was deleted) is sent as the error; a lost
/// connection keeps what the app has.
async fn send_detail(
    client: &mut Client,
    tx: &UnboundedSender<Update>,
    task: Option<&str>,
) -> bool {
    let Some(task) = task else {
        return true;
    };
    match client
        .call::<TaskDetail>(&TaskRef {
            task: task.to_owned(),
        })
        .await
    {
        Ok(d) => tx.unbounded_send(Update::Detail(Ok(Box::new(d)))).is_ok(),
        Err(ClientError::Rpc(e)) => tx.unbounded_send(Update::Detail(Err(e.message))).is_ok(),
        Err(e) => {
            tracing::warn!(%e, "can't read the task");
            true
        }
    }
}

/// Reads the Activity screen's feed and sends it with the params it answers; false once the
/// window has gone. A lost connection keeps what the app has.
async fn send_feed(
    client: &mut Client,
    tx: &UnboundedSender<Update>,
    params: Option<&FeedParams>,
) -> bool {
    let Some(params) = params else {
        return true;
    };
    let result = match client.call::<ActivityFeed>(params).await {
        Ok(f) => Ok(f),
        Err(ClientError::Rpc(e)) => Err(e.message),
        Err(e) => {
            tracing::warn!(%e, "can't read the activity feed");
            return true;
        }
    };
    tx.unbounded_send(Update::Feed {
        params: params.clone(),
        result,
    })
    .is_ok()
}

/// Reads the Usage screen's report and sends it with the params it answers; false once the
/// window has gone. A lost connection keeps what the app has.
async fn send_usage(
    client: &mut Client,
    tx: &UnboundedSender<Update>,
    params: Option<&ReportParams>,
) -> bool {
    let Some(params) = params else {
        return true;
    };
    let result = match client.call::<UsageReport>(params).await {
        Ok(r) => Ok(r),
        Err(ClientError::Rpc(e)) => Err(e.message),
        Err(e) => {
            tracing::warn!(%e, "can't read usage");
            return true;
        }
    };
    tx.unbounded_send(Update::Usage {
        params: *params,
        result,
    })
    .is_ok()
}

/// The session a transcript event says stored entries.
fn stored_in(event: &tako_proto::methods::EventParams) -> Option<String> {
    if event.topic != topics::TRANSCRIPT {
        return None;
    }
    serde_json::from_value::<Stored>(event.data.clone())
        .ok()
        .map(|s| s.session)
}

/// The key and title of the task that `event` tells you is done, when the project wants to be
/// told (takod checks).
fn done_in(event: &tako_proto::methods::EventParams) -> Option<(String, String)> {
    let text = |k: &str| event.data.get(k).and_then(Value::as_str);
    if event.topic != topics::ACTIVITY || text("action") != Some("task.done_notified") {
        return None;
    }
    let data: Value = serde_json::from_str(text("data_json")?).ok()?;
    let of = |k: &str| data.get(k).and_then(Value::as_str).map(str::to_owned);
    Some((of("key")?, of("title").unwrap_or_default()))
}

/// Runs the panes' queries, all of them or only those of the sessions in `only`; false once
/// the window has gone.
async fn send_panes(
    client: &mut Client,
    tx: &UnboundedSender<Update>,
    panes: &[TranscriptParams],
    only: Option<&[String]>,
) -> bool {
    for query in panes {
        let wanted = only
            .is_none_or(|sessions| query.session.as_ref().is_some_and(|s| sessions.contains(s)));
        if wanted && !send_transcript(client, tx, query).await {
            return false;
        }
    }
    true
}

/// Runs a Watch page's query and sends the answer with the query it answers; false once the
/// window has gone.
async fn send_transcript(
    client: &mut Client,
    tx: &UnboundedSender<Update>,
    query: &TranscriptParams,
) -> bool {
    let result = match client.call::<TranscriptQuery>(query).await {
        Ok(r) => Ok(r),
        Err(ClientError::Rpc(e)) => Err(e.message),
        Err(e) => {
            tracing::warn!(%e, "can't read the transcript");
            return true;
        }
    };
    tx.unbounded_send(Update::Transcript {
        params: query.clone(),
        result,
    })
    .is_ok()
}

/// Reads the theme rows and settings and sends them; false once the window has gone. A read
/// that fails keeps the look the app already has (the built-in themes at first).
async fn send_look(client: &mut Client, tx: &UnboundedSender<Update>) -> bool {
    match read_look(client).await {
        Ok(look) => tx.unbounded_send(Update::Look(look)).is_ok(),
        Err(e) => {
            tracing::warn!(%e, "can't read the theme settings");
            true
        }
    }
}

async fn read_look(client: &mut Client) -> Result<Look, ClientError> {
    let themes = client
        .call::<SetupList>(&ListParams {
            table: "theme".into(),
        })
        .await?;
    let mut choice = Choice::default();
    for (key, slot) in [
        ("ui.theme", &mut choice.theme),
        ("ui.theme_light", &mut choice.theme_light),
        ("ui.theme_dark", &mut choice.theme_dark),
    ] {
        if let Some(v) = setting(client, key).await?.as_str() {
            v.clone_into(slot);
        }
    }
    if let Some(v) = setting(client, "ui.follow_system").await?.as_bool() {
        choice.follow_system = v;
    }
    let mut native = crate::store::NativeSettings::default();
    if let Some(v) = setting(client, "ui.launch_at_login").await?.as_bool() {
        native.launch_at_login = v;
    }
    if let Some(v) = setting(client, "ui.menu_bar").await?.as_bool() {
        native.menu_bar = v;
    }
    if let Some(v) = setting(client, "ui.accent").await?.as_str() {
        v.clone_into(&mut native.accent);
    }
    let mut text = crate::store::TextSettings::default();
    if let Some(v) = setting(client, "ui.font").await?.as_str() {
        v.clone_into(&mut text.ui);
    }
    if let Some(v) = setting(client, "ui.font_mono").await?.as_str() {
        v.clone_into(&mut text.mono);
    }
    if let Some(v) = setting(client, "ui.font_size").await?.as_u64() {
        text.size = u8::try_from(v.clamp(11, 16)).unwrap_or(13);
    }
    let mut glass = crate::glass::GlassSettings::default();
    if let Some(v) = setting(client, "ui.glass").await?.as_str() {
        glass.mode = crate::glass::Mode::parse(v);
    }
    if let Some(v) = setting(client, "ui.glass_opacity").await?.as_u64() {
        glass.opacity = u8::try_from(v.clamp(40, 100)).unwrap_or(85);
    }
    Ok(Look {
        themes,
        choice,
        native,
        text,
        glass,
    })
}

/// A setting's value; null (the caller's default) when takod refuses the key, so
/// one key can't block the rest.
async fn setting(client: &mut Client, key: &str) -> Result<Value, ClientError> {
    match client
        .call::<SettingGet>(&SettingGetParams {
            key: key.into(),
            ..Default::default()
        })
        .await
    {
        Ok(v) => Ok(v.value),
        Err(ClientError::Rpc(e)) => {
            tracing::warn!(%e, key, "takod refused a setting; using the default");
            Ok(Value::Null)
        }
        Err(e) => Err(e),
    }
}

/// Reads the projects and sends them; false once the window has gone. A failed read keeps the
/// list the app has.
async fn send_projects(client: &mut Client, tx: &UnboundedSender<Update>) -> bool {
    match read_projects(client).await {
        Ok((p, setup)) => {
            tx.unbounded_send(Update::Projects(p)).is_ok()
                && tx.unbounded_send(Update::Setup(Box::new(setup))).is_ok()
        }
        Err(e) => {
            tracing::warn!(%e, "can't read the projects");
            true
        }
    }
}

async fn read_projects(client: &mut Client) -> Result<(Vec<ProjectInfo>, Setup), ClientError> {
    let list = |table: &str| ListParams {
        table: table.into(),
    };
    let projects = client.call::<SetupList>(&list("project")).await?;
    let workspaces = client.call::<SetupList>(&list("workspace")).await?;
    let infos = project_infos(&projects, &workspaces);
    let setup = Setup {
        templates: client.call::<SetupList>(&list("prompt_template")).await?,
        agents: client.call::<SetupList>(&list("agent")).await?,
        role_defaults: client
            .call::<SetupList>(&list("project_role_default"))
            .await?,
        settings: client.call::<SetupList>(&list("setting")).await?,
        cli_adapters: client.call::<SetupList>(&list("cli_adapter")).await?,
        keybindings: client.call::<SetupList>(&list("keybinding")).await?,
        task_types: client.call::<SetupList>(&list("task_type")).await?,
        workflows: client
            .call::<SetupList>(&list("workflow_definition"))
            .await?,
        sources: client.call::<SetupList>(&list("task_source")).await?,
        mappings: client.call::<SetupList>(&list("workflow_mapping")).await?,
        roles: client.call::<SetupList>(&list("role")).await?,
        stage_types: client.call::<SetupList>(&list("stage_type")).await?,
        projects,
        workspaces,
    };
    Ok((infos, setup))
}

/// The switcher's rows: projects not archived, each with its workspace count and its active
/// workspaces.
fn project_infos(projects: &[Value], workspaces: &[Value]) -> Vec<ProjectInfo> {
    let text = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let live = |v: &Value| v.get("archived_at").is_none_or(Value::is_null);
    let pick = |v: &Value, code: &str| Pick {
        code: text(v, code),
        name: text(v, "name"),
    };
    projects
        .iter()
        .filter(|p| live(p))
        .map(|p| {
            let id = text(p, "id");
            let own = |v: &&Value| v.get("project_id").and_then(Value::as_str) == Some(id.as_str());
            let count = workspaces.iter().filter(own).count();
            let workspace_picks = workspaces
                .iter()
                .filter(own)
                .filter(|w| {
                    w.get("status")
                        .and_then(Value::as_str)
                        .is_none_or(|s| s == "active")
                })
                .map(|w| pick(w, "short_code"))
                .collect();
            ProjectInfo {
                name: text(p, "name"),
                key: text(p, "key_prefix"),
                workspaces: count,
                workspace_picks,
                id,
            }
        })
        .collect()
}

/// Reads tasks, sessions and agents for the palette and sends them; false once the window has
/// gone. A failed read keeps what the app has.
async fn send_finder(
    client: &mut Client,
    tx: &UnboundedSender<Update>,
    lists: &mut Lists,
    which: [bool; 3],
) -> bool {
    let read = async {
        let list = |table: &str| ListParams {
            table: table.into(),
        };
        if which[0] {
            lists.tasks = client.call::<SetupList>(&list("task")).await?;
        }
        if which[1] {
            lists.sessions = client.call::<SetupList>(&list("session")).await?;
        }
        if which[2] {
            lists.agents = client.call::<SetupList>(&list("agent")).await?;
        }
        Ok::<_, ClientError>(())
    };
    match read.await {
        Ok(()) => {
            let f = finder(&lists.tasks, &lists.sessions, &lists.agents);
            let work = WorkRows {
                sessions: lists.sessions.clone(),
                tasks: lists.tasks.clone(),
            };
            tx.unbounded_send(Update::Finder(f)).is_ok()
                && tx.unbounded_send(Update::Work(Box::new(work))).is_ok()
        }
        Err(e) => {
            tracing::warn!(%e, "can't read tasks, sessions and agents");
            true
        }
    }
}

/// The rows the finder is built from, as last read.
#[derive(Debug, Default)]
struct Lists {
    tasks: Vec<Value>,
    sessions: Vec<Value>,
    agents: Vec<Value>,
}

impl Lists {
    /// Which lists to read: tasks, sessions, agents.
    const ALL: [bool; 3] = [true; 3];
    const NONE: [bool; 3] = [false; 3];
}

fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A grid notification as the pane reads it.
fn grid_event(event: tako_proto::methods::EventParams) -> TermEvent {
    let subscription = event.subscription.0;
    if event.data.get("lagged").is_some() {
        return TermEvent::Lagged { subscription };
    }
    if event.data.get("ended").is_some() {
        return TermEvent::Ended { subscription };
    }
    match serde_json::from_value::<tako_pty::Update>(event.data) {
        Ok(update) => TermEvent::Grid {
            subscription,
            update: Box::new(update),
        },
        // An update the pane can't read leaves it behind: attaching again catches it up.
        Err(_) => TermEvent::Lagged { subscription },
    }
}

fn screen_of(value: Option<Value>) -> Option<Box<tako_pty::Screen>> {
    value
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value(v).ok())
        .map(Box::new)
}

/// Runs a pane's session call.
async fn attach(client: &mut Client, session: String) -> TermEvent {
    let out = client
        .call::<SessionAttach>(&SessionParams {
            session: session.clone(),
        })
        .await;
    TermEvent::Attached {
        session,
        result: out
            .map_err(|e| e.to_string())
            .map(|r: AttachResult| Attached {
                status: r.status,
                screen: screen_of(r.screen),
                subscription: r.subscription.map(|s| s.0),
                watch_only: r.watch_only,
            }),
    }
}

async fn term(client: &mut Client, request: TermRequest) -> TermEvent {
    let session = request.session().to_owned();
    let failed = |e: ClientError| TermEvent::Failed {
        session: session.clone(),
        error: e.to_string(),
    };
    match request {
        // Resume: attaching starts a session that has no program.
        TermRequest::Attach(session) => attach(client, session).await,
        TermRequest::Stop(session) => {
            let result = client
                .call::<SessionStop>(&SessionParams {
                    session: session.clone(),
                })
                .await
                .map_err(|e| e.to_string());
            TermEvent::Stopped { session, result }
        }
        TermRequest::Restart(session) => {
            match client
                .call::<SessionStop>(&SessionParams {
                    session: session.clone(),
                })
                .await
            {
                Ok(_) => attach(client, session).await,
                Err(e) => failed(e),
            }
        }
        TermRequest::Screen(session) => {
            match client
                .call::<SessionScreen>(&SessionParams {
                    session: session.clone(),
                })
                .await
            {
                Ok(v) => TermEvent::Screen {
                    session,
                    screen: screen_of(v),
                },
                Err(e) => failed(e),
            }
        }
        TermRequest::Detach {
            session,
            subscription,
        } => client
            .call::<SessionDetach>(&DetachParams {
                session,
                subscription: tako_proto::methods::SubscriptionId(subscription),
            })
            .await
            .map_or_else(failed, |_| TermEvent::Done),
        TermRequest::Input {
            session,
            text,
            paste,
            quiet,
        } => client
            .call::<SessionInput>(&InputParams {
                session,
                text,
                paste,
                quiet,
            })
            .await
            .map_or_else(failed, |_| TermEvent::Done),
        TermRequest::Resize {
            session,
            cols,
            rows,
        } => client
            .call::<SessionResize>(&ResizeParams {
                session,
                cols,
                rows,
            })
            .await
            .map_or_else(failed, |_| TermEvent::Done),
    }
}

/// The palette's tasks (newest first), sessions not closed, and agents not retired.
fn finder(tasks: &[Value], sessions: &[Value], agents: &[Value]) -> Finder {
    let (tasks_by_id, agents_by_id) = (tasks, agents);
    let open: Vec<&Value> = sessions
        .iter()
        .filter(|s| text(s, "status") != "closed")
        .collect();
    let tasks = tasks
        .iter()
        .rev()
        .map(|t| Found {
            id: text(t, "id"),
            label: format!("{} {}", text(t, "key"), text(t, "title")),
            hint: crate::live::state_title(&text(t, "lifecycle_state")).to_owned(),
        })
        .collect();
    let sessions = sessions
        .iter()
        .rev()
        .filter(|s| text(s, "status") != "closed")
        .map(|s| Found {
            id: text(s, "id"),
            label: text(s, "handle"),
            hint: status_label(&text(s, "status")),
        })
        .collect();
    let agents = agents
        .iter()
        .filter(|a| text(a, "status") != "retired")
        .map(|a| Found {
            id: text(a, "id"),
            label: text(a, "name"),
            hint: text(a, "title")
                .chars()
                .next()
                .map_or_else(|| status_label(&text(a, "role")), |_| text(a, "title")),
        })
        .collect();
    let task_of = |id: &str| tasks_by_id.iter().find(|t| text(t, "id") == id);
    let mut rows: Vec<SessionRow> = open
        .iter()
        .map(|s| {
            let task = task_of(&text(s, "task_id"));
            let agent = agents_by_id
                .iter()
                .find(|a| text(a, "id") == text(s, "agent_id"))
                .map(|a| text(a, "name"))
                .unwrap_or_default();
            SessionRow {
                id: text(s, "id"),
                handle: text(s, "handle"),
                status: text(s, "status"),
                task_key: task.map(|t| text(t, "key")).unwrap_or_default(),
                task: task.map(|t| text(t, "title")).unwrap_or_default(),
                agent,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        (&a.task_key, &a.agent, &a.handle).cmp(&(&b.task_key, &b.agent, &b.handle))
    });
    Finder {
        tasks,
        sessions,
        agents,
        rows,
    }
}

/// Reads the keybinding rows and the leader key and sends them; false once the window has gone.
async fn send_keys(client: &mut Client, tx: &UnboundedSender<Update>) -> bool {
    let read = async {
        let rows = client
            .call::<SetupList>(&ListParams {
                table: "keybinding".into(),
            })
            .await?;
        let leader = setting(client, "keys.leader").await?;
        Ok::<_, ClientError>((rows, leader))
    };
    match read.await {
        Ok((rows, leader)) => tx
            .unbounded_send(Update::Keys {
                rows: key_rows(&rows),
                leader: leader
                    .as_str()
                    .filter(|l| !l.trim().is_empty())
                    .unwrap_or("space")
                    .trim()
                    .to_lowercase(),
            })
            .is_ok(),
        Err(e) => {
            tracing::warn!(%e, "can't read the key bindings");
            true
        }
    }
}

/// The rows that aren't disabled, built-ins first so your own rows are checked against them.
fn key_rows(rows: &[Value]) -> Vec<Binding> {
    let flag = |v: &Value, k: &str| match v.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        _ => false,
    };
    let mut out: Vec<(bool, Binding)> = rows
        .iter()
        .filter(|r| !flag(r, "disabled"))
        .map(|r| {
            let args = r
                .get("args_json")
                .and_then(Value::as_str)
                .and_then(|a| serde_json::from_str(a).ok());
            (
                !flag(r, "is_builtin"),
                Binding {
                    context: text(r, "context"),
                    keys: text(r, "keys"),
                    command: text(r, "command"),
                    args,
                },
            )
        })
        .collect();
    out.sort_by_key(|(mine, _)| *mine);
    out.into_iter().map(|(_, b)| b).collect()
}

/// Whether an activity event is about an entity `affects` cares for (or entries were skipped).
fn changes(data: &Value, affects: fn(&str) -> bool) -> bool {
    data.get("lagged").is_some()
        || data
            .get("entity_type")
            .and_then(Value::as_str)
            .is_some_and(affects)
}

/// Whether an activity event can change the project list.
fn changes_projects(data: &Value) -> bool {
    data.get("lagged").is_some()
        || data
            .get("entity_type")
            .and_then(Value::as_str)
            .is_some_and(affects_projects)
}

/// Whether an activity event can change the theme: a setting or a theme row changed.
fn changes_look(data: &Value) -> bool {
    data.get("lagged").is_some()
        || matches!(
            data.get("entity_type").and_then(Value::as_str),
            Some("setting" | "theme")
        )
}

/// Reads the Tasks screen's tasks and sends them; false once the window has gone. A failed read
/// keeps what the app has.
async fn send_board(client: &mut Client, tx: &UnboundedSender<Update>) -> bool {
    match client.call::<TaskBoard>(&()).await {
        Ok(b) => tx.unbounded_send(Update::Board(b)).is_ok(),
        Err(e) => {
            tracing::warn!(%e, "can't read the tasks");
            true
        }
    }
}

/// Reads the pending approvals (Needs you) and sends them; false once the window has gone. A
/// failed read keeps what the app has.
async fn send_approvals(client: &mut Client, tx: &UnboundedSender<Update>) -> bool {
    match client
        .call::<ApprovalList>(&ApprovalListParams::default())
        .await
    {
        Ok(rows) => tx.unbounded_send(Update::Approvals(rows)).is_ok(),
        Err(e) => {
            tracing::warn!(%e, "can't read the approvals");
            true
        }
    }
}

/// Reads the dashboard's lists and sends them; false once the window has gone. A failed read
/// keeps what the app has.
async fn send_summary(client: &mut Client, tx: &UnboundedSender<Update>) -> bool {
    match client.call::<DashboardSummary>(&()).await {
        Ok(s) => tx.unbounded_send(Update::Summary(s)).is_ok(),
        Err(e) => {
            tracing::warn!(%e, "can't read the dashboard");
            true
        }
    }
}

async fn read_counts(client: &mut Client) -> Result<Counts, ClientError> {
    client.call::<DashboardCounts>(&()).await
}

/// Whether an activity event can change the counts: an entry about a counted entity, or a
/// `lagged` notice (entries were skipped, so any of them might have).
fn needs_recount(data: &Value) -> bool {
    if data.get("lagged").is_some() {
        return true;
    }
    data.get("entity_type")
        .and_then(Value::as_str)
        .is_some_and(affects_counts)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::OnceLock;
    use std::time::Instant;

    use serde_json::json;
    use tako_client::launch::user_hello;
    use tako_proto::setup::{TaskCreate, TaskCreateParams};

    use super::*;

    #[test]
    fn a_finished_task_is_told_from_its_event_only() {
        let event = |topic: &str, action: &str| tako_proto::methods::EventParams {
            topic: topic.into(),
            data: json!({
                "action": action,
                "data_json": r#"{"key":"SHOP-8","title":"Fix the badge"}"#,
            }),
            subscription: serde_json::from_value(json!(1)).unwrap(),
        };
        assert_eq!(
            done_in(&event(topics::ACTIVITY, "task.done_notified")),
            Some(("SHOP-8".into(), "Fix the badge".into()))
        );
        assert_eq!(done_in(&event(topics::ACTIVITY, "delivery.done")), None);
        assert_eq!(
            done_in(&event(topics::TRANSCRIPT, "task.done_notified")),
            None
        );
    }

    #[test]
    fn recounts_on_counted_entities_and_lag_only() {
        assert!(needs_recount(&json!({"entity_type": "task"})));
        assert!(needs_recount(&json!({"lagged": 4})));
        assert!(!needs_recount(&json!({"entity_type": "message"})));
        assert!(!needs_recount(&json!({})));
        assert!(changes_look(&json!({"entity_type": "setting"})));
        assert!(!changes_look(&json!({"entity_type": "task"})));
        assert!(changes_projects(&json!({"entity_type": "workspace"})));
        assert!(!changes_projects(&json!({"entity_type": "task"})));
    }

    /// A burst of events adds up to one set of reads: what any of them made stale.
    #[test]
    fn a_burst_of_events_is_read_once() {
        let event = |topic: &str, data: Value| tako_proto::methods::EventParams {
            subscription: tako_proto::methods::SubscriptionId(1),
            topic: topic.into(),
            data,
        };
        let stored = |session: &str| {
            event(
                topics::TRANSCRIPT,
                json!({"session": session, "entries": 1, "last": "e1"}),
            )
        };
        // What an agent writes makes nothing stale: its page is asked for by session.
        let mut dirty = Dirty::default();
        dirty.add(stored("s2"));
        assert_eq!(dirty, Dirty::default());
        // Ten moved tasks and a changed setting: one of each read.
        for _ in 0..10 {
            dirty.add(event(topics::ACTIVITY, json!({"entity_type": "task"})));
        }
        dirty.add(event(topics::ACTIVITY, json!({"entity_type": "setting"})));
        assert_eq!(
            dirty,
            Dirty {
                activity: true,
                look: true,
                projects: true,
                lists: [true, false, false],
                keys: true,
                counts: true,
            }
        );
    }

    #[test]
    fn archived_projects_are_left_out_and_workspaces_listed() {
        let projects = [
            json!({"id": "p1", "name": "Shop", "key_prefix": "SHOP", "archived_at": null}),
            json!({"id": "p2", "name": "Old", "key_prefix": "OLD", "archived_at": 5}),
        ];
        let ws = [
            json!({"project_id": "p1", "short_code": "be", "name": "Backend", "status": "active"}),
            json!({"project_id": "p1", "short_code": "fe", "name": "Frontend"}),
            json!({"project_id": "p1", "short_code": "old", "name": "Old", "status": "archived"}),
            json!({"project_id": "p2"}),
        ];
        assert_eq!(
            project_infos(&projects, &ws),
            vec![ProjectInfo {
                id: "p1".into(),
                name: "Shop".into(),
                key: "SHOP".into(),
                workspaces: 3,
                workspace_picks: vec![
                    Pick {
                        code: "be".into(),
                        name: "Backend".into()
                    },
                    Pick {
                        code: "fe".into(),
                        name: "Frontend".into()
                    }
                ],
            }]
        );
    }

    /// takod, built by cargo (a no-op when it's fresh); cargo names the binary, wherever the
    /// target directory is.
    fn takod() -> PathBuf {
        static TAKOD: OnceLock<PathBuf> = OnceLock::new();
        TAKOD
            .get_or_init(|| {
                let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
                let out = Command::new(cargo)
                    .args([
                        "build",
                        "-p",
                        "tako-daemon",
                        "--bin",
                        "takod",
                        "--message-format=json",
                    ])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "building takod");
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .find_map(|m| Some(PathBuf::from(m.get("executable")?.as_str()?)))
                    .expect("cargo names takod")
            })
            .clone()
    }

    /// The next update, or a panic after `secs`.
    fn next(rx: &mut UnboundedReceiver<Update>, secs: u64) -> Update {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            match rx.try_recv() {
                Ok(u) => return u,
                Err(futures::channel::mpsc::TryRecvError::Closed) => {
                    panic!("connection thread ended")
                }
                Err(_) => {
                    assert!(Instant::now() < deadline, "no update in {secs}s");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    fn until_connected(rx: &mut UnboundedReceiver<Update>) -> Counts {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(Instant::now() < deadline, "never connected");
            if let Update::Connected { counts, .. } = next(rx, 20) {
                return counts;
            }
        }
    }

    fn create_task(paths: &Paths, project_id: &str) {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (mut c, _) = Client::connect(&paths.socket, &user_hello(paths, "test"))
                    .await
                    .unwrap();
                c.call::<TaskCreate>(&TaskCreateParams {
                    project: Some(project_id.into()),
                    goal: "Export orders as CSV".into(),
                    priority: None,
                    ..TaskCreateParams::default()
                })
                .await
                .unwrap();
            });
    }

    fn create_project(paths: &Paths) -> String {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (mut c, _) = Client::connect(&paths.socket, &user_hello(paths, "test"))
                    .await
                    .unwrap();
                let mut fields = serde_json::Map::new();
                fields.insert("name".into(), json!("Shop"));
                fields.insert("key_prefix".into(), json!("SHOP"));
                let row = c
                    .call::<tako_proto::setup::ProjectCreate>(&tako_proto::setup::CreateParams {
                        fields,
                    })
                    .await
                    .unwrap();
                row["id"].as_str().unwrap().to_owned()
            })
    }

    fn stop(paths: &Paths) {
        let pid = std::fs::read_to_string(paths.pid()).unwrap_or_default();
        let pid = pid.trim();
        if pid.is_empty() {
            return;
        }
        #[cfg(unix)]
        let _ = Command::new("kill").args(["-9", pid]).status();
        #[cfg(windows)]
        let _ = Command::new("taskkill").args(["/F", "/PID", pid]).status();
    }

    /// Starts takod, shows live counts that change when a task is created, and comes back when
    /// takod is killed (starting it again).
    #[test]
    fn starts_takod_counts_live_and_recovers_after_a_kill() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let launcher = Launcher {
            takod: takod(),
            home: Some(home.path().to_path_buf()),
        };
        let (mut rx, _control) = spawn(paths.clone(), launcher).unwrap();

        let first = until_connected(&mut rx);
        assert_eq!(first.total_tasks(), 0);
        let mut saw_projects = false;
        let mut saw_task = false;
        let mut saw_summary = false;
        loop {
            match next(&mut rx, 20) {
                Update::Look(look) => {
                    assert!(look.themes.len() >= 19, "the seeded themes");
                    assert_eq!(look.choice, Choice::default());
                }
                Update::Keys { rows, leader } => {
                    assert_eq!(leader, "space");
                    assert!(
                        rows.iter().any(|r| r.keys == "<leader> g t"),
                        "the vim preset"
                    );
                    break;
                }
                _ => {}
            }
        }

        let project = create_project(&paths);
        create_task(&paths, &project);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match next(&mut rx, 20) {
                Update::Projects(p) if p.len() == 1 => {
                    assert_eq!(p[0].name, "Shop");
                    saw_projects = true;
                }
                Update::Finder(f) if f.tasks.len() == 1 => {
                    assert!(f.tasks[0].label.starts_with("SHOP-1 "), "{:?}", f.tasks);
                    saw_task = true;
                }
                Update::Summary(sm) if sm.tasks.len() == 1 => {
                    // The dashboard's numbers come from the same rows as the counts.
                    assert_eq!(sm.tasks[0].key, "SHOP-1");
                    assert_eq!(sm.slots.len(), 1);
                    assert_eq!(sm.slots[0].max, 2, "the default max_parallel_tasks");
                    assert!(!sm.activity.is_empty());
                    saw_summary = true;
                }
                Update::Counts(c) if c.total_tasks() >= 1 && saw_task && saw_summary => {
                    assert_eq!(c.projects, 1);
                    break;
                }
                _ => {}
            }
            assert!(Instant::now() < deadline, "task never counted");
        }
        assert!(saw_projects, "the new project reached the switcher");
        assert!(saw_task, "the new task reached the palette");
        assert!(saw_summary, "the new task reached the dashboard");

        let old_pid = std::fs::read_to_string(paths.pid()).unwrap();
        stop(&paths);
        loop {
            match next(&mut rx, 20) {
                Update::Disconnected { .. } => break,
                Update::Stopped => panic!("a kill is a crash, not a manual stop"),
                _ => {}
            }
        }
        let back = until_connected(&mut rx);
        assert!(back.total_tasks() >= 1, "data survives the restart");
        let new_pid = std::fs::read_to_string(paths.pid()).unwrap();
        assert_ne!(old_pid.trim(), new_pid.trim(), "takod was started again");

        drop(rx);
        stop(&paths);
    }

    /// A `daemon.stop` call leaves takod stopped: the app shows it stopped and starts nothing
    /// until asked, then starts it.
    #[test]
    fn a_manual_stop_stays_stopped_until_the_user_starts_takod() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let launcher = Launcher {
            takod: takod(),
            home: Some(home.path().to_path_buf()),
        };
        let (mut rx, control) = spawn(paths.clone(), launcher).unwrap();
        until_connected(&mut rx);

        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (mut c, _) = Client::connect(&paths.socket, &user_hello(&paths, "test"))
                    .await
                    .unwrap();
                c.call::<tako_proto::setup::DaemonStop>(&()).await.unwrap();
            });
        loop {
            match next(&mut rx, 20) {
                Update::Stopped => break,
                Update::Connected { .. } => panic!("takod was started again"),
                _ => {}
            }
        }
        assert!(paths.stopped_marker().exists());
        // Nothing restarts it while it is left alone.
        std::thread::sleep(Duration::from_millis(1500));
        while let Ok(u) = rx.try_recv() {
            assert!(
                !matches!(u, Update::Connected { .. } | Update::Connecting),
                "takod was started again: {u:?}"
            );
        }
        assert!(paths.stopped_marker().exists(), "takod is still stopped");

        control.start();
        until_connected(&mut rx);
        assert!(
            !paths.stopped_marker().exists(),
            "a start clears the marker"
        );

        drop(rx);
        stop(&paths);
    }

    /// A key takod refuses reads as null, so the
    /// theme and the other look settings still arrive.
    #[test]
    fn a_refused_setting_reads_as_its_default() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let launcher = Launcher {
            takod: takod(),
            home: Some(home.path().to_path_buf()),
        };
        let (mut rx, _control) = spawn(paths.clone(), launcher).unwrap();
        until_connected(&mut rx);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (mut c, _) = Client::connect(&paths.socket, &user_hello(&paths, "test"))
                    .await
                    .unwrap();
                assert_eq!(
                    setting(&mut c, "ui.no_such_key").await.unwrap(),
                    Value::Null
                );
                assert_eq!(read_look(&mut c).await.unwrap().choice, Choice::default());
            });
        drop(rx);
        stop(&paths);
    }
}
