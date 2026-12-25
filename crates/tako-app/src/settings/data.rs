//! Settings → Data and daemon: takod's health at a glance, the daemon and its event readers,
//! backups (make, restore, delete), and every table Tako keeps, by area. The page asks takod
//! again every few seconds while it shows.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    Keystroke, ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled as _, div, px,
};
use tako_proto::setup::{DaemonInfo, DeleteBackupParams, TableCount};

use super::model::{self, KEEP};
use super::templates::{FIND_MAX, Find, FindLook, card, tag};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::connection::{Request, SetupCall};
use crate::theme::Theme;

/// How often the page asks takod again while it shows.
const REFRESH: Duration = Duration::from_secs(5);
/// The number of the row on how long old data stays: it is in no list the keys go through.
const KEEP_ROW: usize = 900;
/// Below this width the daemon and its readers stack, and the key hints go.
const NARROW: f32 = 700.0;
/// A newest backup older than this is flagged.
const STALE_BACKUP_MS: i64 = 7 * DAY;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The part of the app a table belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Area {
    /// Tasks, their runs, checks and approvals.
    Work,
    /// Agents, sessions and transcripts.
    Agents,
    /// Messages between you and the agents.
    Messages,
    /// Projects and workspaces.
    Projects,
    /// Settings, keys, themes, templates, workflows.
    Settings,
    /// takod's own bookkeeping.
    Daemon,
}

impl Area {
    const EVERY: [Self; 6] = [
        Self::Work,
        Self::Agents,
        Self::Messages,
        Self::Projects,
        Self::Settings,
        Self::Daemon,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Work => "WORK",
            Self::Agents => "AGENTS AND SESSIONS",
            Self::Messages => "MESSAGES",
            Self::Projects => "PROJECTS",
            Self::Settings => "SETTINGS",
            Self::Daemon => "DAEMON",
        }
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::Work => path::TASKS,
            Self::Agents => path::AGENTS,
            Self::Messages => path::MESSAGE,
            Self::Projects => path::PROJECTS,
            Self::Settings => path::SETTINGS,
            Self::Daemon => path::SERVER,
        }
    }

    /// Where `table` belongs; takod's own area when it's one this build doesn't know.
    pub(crate) fn of(table: &str) -> Self {
        match table {
            "activity_log" | "event_consumer" | "daemon_instance" => Self::Daemon,
            "setting" | "keybinding" | "theme" | "prompt_template" | "cli_adapter"
            | "task_type" => Self::Settings,
            "project" | "workspace" | "project_role_default" => Self::Projects,
            "message" | "message_delivery" => Self::Messages,
            "terminal_snapshot" | "transcript_entry" => Self::Agents,
            t if t.starts_with("workflow_") => Self::Settings,
            t if t.starts_with("agent") || t.starts_with("session") => Self::Agents,
            t if t.starts_with("task")
                || t.starts_with("delivery")
                || t.starts_with("stage_")
                || t.ends_with("_file")
                || t.ends_with("_run")
                || t.ends_with("_execution")
                || matches!(t, "approval" | "intake_decision") =>
            {
                Self::Work
            }
            _ => Self::Daemon,
        }
    }
}

/// A table's name in words: `transcript_entry` reads "Transcript lines".
pub(crate) fn table_label(name: &str) -> String {
    let known = match name {
        "agent_session" => "Sessions",
        "transcript_entry" => "Transcript lines",
        "activity_log" => "Activity log",
        "event_consumer" => "Event readers",
        "daemon_instance" => "Daemon starts",
        "cli_adapter" => "Agent CLIs",
        "check_run" => "Checks",
        "task" => "Tasks",
        "task_type" => "Task types",
        "agent" => "Agents",
        "message" => "Messages",
        "project" => "Projects",
        "workspace" => "Workspaces",
        "setting" => "Settings",
        "keybinding" => "Keybindings",
        "theme" => "Themes",
        "prompt_template" => "Prompt templates",
        "approval" => "Approvals",
        "delivery" => "Deliveries",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    let mut words = name.replace('_', " ");
    if let Some(first) = words.get(..1) {
        let up = first.to_uppercase();
        words.replace_range(..1, &up);
    }
    words
}

/// What an event reader does, in a few words; its own name when this build doesn't know it.
pub(crate) fn reader_label(name: &str) -> &str {
    match name {
        "notifier" => "Notifications",
        "orchestrator.watch" => "Stalled agents",
        "messaging.escalate" => "Unread urgent messages",
        "session.failure_watch" => "Failed sessions",
        other => other,
    }
}

/// A length of time in its two largest parts: `2 h 14 m`.
pub(crate) fn span(ms: i64) -> String {
    let ms = ms.max(0);
    let (d, h, m) = (ms / DAY, ms % DAY / HOUR, ms % HOUR / MINUTE);
    match (d, h, m) {
        (0, 0, 0) => "under a minute".into(),
        (0, 0, m) => format!("{m} m"),
        (0, h, m) => format!("{h} h {m:02} m"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

/// How long ago `at` was: `just now`, `12 minutes ago`, `3 days ago`.
pub(crate) fn ago(now: i64, at: i64) -> String {
    let gone = (now - at).max(0);
    let say = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match gone {
        g if g < MINUTE => "just now".into(),
        g if g < HOUR => say(g / MINUTE, "minute"),
        g if g < DAY => say(g / HOUR, "hour"),
        g => say(g / DAY, "day"),
    }
}

/// Unix ms as a short UTC date and time, the year left off: `17 Dec, 10:15 UTC`.
pub(crate) fn when(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let name = usize::try_from(month - 1)
        .ok()
        .and_then(|m| MONTHS.get(m))
        .copied()
        .unwrap_or("?");
    format!(
        "{day} {name}, {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}

pub(crate) fn size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let b = bytes as f64;
    if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

fn count(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// What the page says about the daemon in one look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Health {
    /// Readers with events still to handle.
    pub(crate) behind: usize,
    /// The most events any reader is behind.
    pub(crate) most_behind: i64,
    /// The run before this one ended without a clean stop, and when it started.
    pub(crate) crashed: Option<i64>,
    /// When the newest backup was made.
    pub(crate) last_backup: Option<i64>,
    /// There is no backup, or the newest is old.
    pub(crate) backup_due: bool,
}

impl Health {
    pub(crate) fn of(d: &DaemonInfo, now: i64) -> Self {
        let last_backup = d.backups.iter().map(|b| b.created_at).max();
        Self {
            behind: d.consumers.iter().filter(|r| r.behind > 0).count(),
            most_behind: d.consumers.iter().map(|r| r.behind).max().unwrap_or(0),
            crashed: d
                .starts
                .iter()
                .find(|s| s.state != "running")
                .filter(|s| s.state == "crash")
                .map(|s| s.stopped_at.unwrap_or(s.started_at)),
            last_backup,
            backup_due: last_backup.is_none_or(|at| now - at > STALE_BACKUP_MS),
        }
    }
}

impl TakoApp {
    /// Reads takod's status again the next time Data and daemon shows.
    pub(crate) fn settings_refresh_daemon(&mut self) {
        self.settings_ui.daemon_asked = false;
    }

    /// Asks takod for its status once per visit, and again after each refresh.
    pub(super) fn settings_ask_daemon(&mut self, cx: &mut Context<Self>) {
        if !self.settings_ui.daemon_asked {
            self.settings_ui.daemon_asked = self
                .control
                .as_ref()
                .is_some_and(|c| c.send(Request::Daemon));
        }
        if self.settings_ui.data_tick.is_some() {
            return;
        }
        self.settings_ui.data_tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let showing = this.update(cx, |app, cx| {
                    let showing = app.on_settings() && app.settings_ui.section == model::DATA;
                    if showing {
                        app.settings_ui.daemon_asked = false;
                        cx.notify();
                    }
                    showing
                });
                if !matches!(showing, Ok(true)) {
                    break;
                }
            }
            let _gone = this.update(cx, |app, _| app.settings_ui.data_tick = None);
        }));
    }

    fn daemon_info(&self) -> Option<&DaemonInfo> {
        match &self.store.daemon {
            Some(Ok(d)) => Some(d),
            _ => None,
        }
    }

    fn focused_backup(&self) -> Option<tako_proto::setup::Backup> {
        let d = self.daemon_info()?;
        let at = self.settings_ui.row.min(d.backups.len().checked_sub(1)?);
        d.backups.get(at).cloned()
    }

    pub(super) fn settings_backup(&mut self, cx: &mut Context<Self>) {
        self.projects_send(SetupCall::Backup, cx);
    }

    /// Restores the focused backup, once you confirm.
    pub(super) fn settings_restore(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.focused_backup() else {
            self.toast("No backup to restore yet: back up first".into(), cx);
            return;
        };
        self.ask(
            crate::confirm::Confirm {
                title: format!("Restore {}?", b.name).into(),
                body: "Every project, task, agent and setting is replaced with this backup. \
                       Tako first keeps a copy of today's data in the backups folder."
                    .into(),
                label: "Restore backup".into(),
                danger: true,
                action: crate::confirm::ConfirmAction::RestoreBackup { path: b.path },
            },
            cx,
        );
    }

    /// Deletes the focused backup, once you confirm.
    pub(super) fn settings_delete_backup(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.focused_backup() else {
            return;
        };
        self.ask(
            crate::confirm::Confirm {
                title: format!("Delete {}?", b.name).into(),
                body: format!(
                    "The backup from {} ({}) is removed from disk. This can't be undone.",
                    when(b.created_at),
                    size(b.bytes)
                )
                .into(),
                label: "Delete backup".into(),
                danger: true,
                action: crate::confirm::ConfirmAction::Setup(SetupCall::DeleteBackup(
                    DeleteBackupParams { path: b.path },
                )),
            },
            cx,
        );
    }

    pub(super) fn settings_export(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self
            .daemon_info()
            .and_then(|d| Path::new(&d.backups_dir).parent().map(Path::to_path_buf))
        else {
            self.toast("takod's data folder isn't known yet".into(), cx);
            return;
        };
        let path = dir.join("tako.toml").display().to_string();
        self.projects_send(SetupCall::Export(path), cx);
    }

    /// Asks before takod restarts: every agent stops with it, and goes on after.
    pub(super) fn settings_ask_restart(&mut self, cx: &mut Context<Self>) {
        self.ask(
            crate::confirm::Confirm {
                title: "Restart takod?".into(),
                body: "Every running agent and terminal stops now. Agents that were working resume once it \
                       is back, unless you turned that off in Sessions."
                    .into(),
                label: "Restart takod".into(),
                danger: true,
                action: crate::confirm::ConfirmAction::RestartDaemon,
            },
            cx,
        );
    }

    pub(crate) fn settings_restart(&mut self, cx: &mut Context<Self>) {
        let sent = self
            .control
            .as_ref()
            .is_some_and(crate::connection::Control::restart);
        if sent {
            self.settings_ui.daemon_asked = false;
            self.toast("Restarting takod…".into(), cx);
        }
    }

    fn data_copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast(format!("Copied {what}"), cx);
    }

    pub(super) fn data_find(&mut self) {
        let find = &mut self.settings_ui.table_find;
        find.on = true;
        find.caret.place(&find.text, find.text.len(), false);
    }

    /// A key while a find box on a settings page has them. `pick` names the box.
    pub(crate) fn settings_find_key(
        &mut self,
        pick: fn(&mut Self) -> &mut Find,
        ks: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let pasted = (crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste))
            .then(|| cx.read_from_clipboard().and_then(|c| c.text()))
            .flatten();
        let find = pick(self);
        let m = ks.modifiers;
        if find.caret.key(&mut find.text, ks, false).is_some() {
            // An editing key: the caret did it.
        } else if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) {
            if let Some(text) = pasted {
                let text = crate::keys::paste_text(&text, false);
                find.caret.insert(&mut find.text, &text, Some(FIND_MAX));
            }
        } else {
            match ks.key.as_str() {
                "escape" => find.clear(),
                "enter" | "tab" | "down" => find.on = false,
                "space" => find.caret.insert(&mut find.text, " ", Some(FIND_MAX)),
                k => match crate::keys::typed(ks) {
                    Some(c) => find.caret.insert(&mut find.text, c, Some(FIND_MAX)),
                    // Quit and close-window go on to their bindings; other shortcuts wait.
                    None if m.platform || m.control || m.alt => return matches!(k, "q" | "w"),
                    None => {}
                },
            }
        }
        cx.notify();
        true
    }

    /// The tables the find box leaves, under their areas.
    pub(crate) fn data_tables(&self) -> Vec<(Area, Vec<TableCount>)> {
        let Some(d) = self.daemon_info() else {
            return Vec::new();
        };
        let query = self.settings_ui.table_find.query();
        Area::EVERY
            .into_iter()
            .map(|area| {
                let mut rows: Vec<TableCount> = d
                    .tables
                    .iter()
                    .filter(|tb| Area::of(&tb.name) == area)
                    .filter(|tb| {
                        query.is_empty()
                            || tb.name.contains(&query)
                            || table_label(&tb.name).to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect();
                rows.sort_by(|a, b| b.rows.cmp(&a.rows).then(a.name.cmp(&b.name)));
                (area, rows)
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect()
    }

    /// Data and daemon: the health tiles, takod and its readers, backups and the tables.
    pub(super) fn settings_data_view(&self, t: &Arc<Theme>) -> AnyElement {
        let d = match &self.store.daemon {
            None => return StateView::loading(t, "Asking takod…").into_any_element(),
            Some(Err(e)) => {
                return StateView::empty(t, "Can't read takod's status", e).into_any_element();
            }
            Some(Ok(d)) => d,
        };
        let now = crate::usage::now_ms();
        let health = Health::of(d, now);
        let wide = self.settings_ui.room >= NARROW;
        let pair = div().flex().gap(px(14.0));
        let pair = if wide {
            pair.flex_row()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .child(self.data_daemon(t, d, &health, now)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .child(Self::data_readers(t, d, &health)),
                )
        } else {
            pair.flex_col()
                .child(self.data_daemon(t, d, &health, now))
                .child(Self::data_readers(t, d, &health))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.data_tiles(t, d, &health, now))
            .child(pair)
            .child(self.data_backups(t, d, &health, now))
            .child(
                crate::agents::setcard(t).child(self.settings_row(t, &KEEP, KEEP_ROW, false, true)),
            )
            .child(self.data_store(t, d))
            .into_any_element()
    }

    fn data_tiles(&self, t: &Arc<Theme>, d: &DaemonInfo, h: &Health, now: i64) -> AnyElement {
        let c = &t.c;
        let tile =
            |glyph: Glyph, label: &'static str, value: String, tone: Option<Rgba>, sub: String| {
                card(t)
                    .flex_1()
                    .min_w(px(130.0))
                    .px(px(14.0))
                    .py(px(11.0))
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg2))
                            .child(Icon::new(glyph, c.fg2).size(13.0))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(7.0))
                            .text_size(px(18.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hsla(tone.unwrap_or(c.fg)))
                            .children(tone.map(|tone| {
                                div()
                                    .size(px(7.0))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(hsla(tone))
                            }))
                            .child(value),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(sub),
                    )
            };
        let up = span(now - d.started_at);
        let daemon_sub = if h.crashed.is_some() {
            "the last run crashed".to_owned()
        } else {
            format!("for {up} · v{}", d.version)
        };
        let readers = match h.behind {
            0 => (
                "Caught up".to_owned(),
                c.green,
                format!("all {} readers", d.consumers.len()),
            ),
            n => (
                format!("{n} behind"),
                c.orange,
                format!("up to {} events", count(h.most_behind)),
            ),
        };
        let backup = match h.last_backup {
            None => ("Never".to_owned(), "back up now to make one".to_owned()),
            Some(at) => (
                ago(now, at),
                d.backups
                    .iter()
                    .max_by_key(|b| b.created_at)
                    .map_or_else(String::new, |b| size(b.bytes)),
            ),
        };
        let rows: i64 = d.tables.iter().map(|tb| tb.rows).sum();
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(12.0))
            .child(tile(
                path::ACTIVITY,
                "DAEMON",
                "Running".into(),
                Some(c.green),
                daemon_sub,
            ))
            .child(tile(
                path::SESSIONS,
                "SESSIONS",
                format!("{} live", d.live_sessions),
                None,
                "kept on restart".into(),
            ))
            .child(tile(
                path::CHECK,
                "EVENT READERS",
                readers.0,
                Some(readers.1),
                readers.2,
            ))
            .child(tile(
                path::ARCHIVE,
                "LAST BACKUP",
                backup.0,
                h.backup_due.then_some(c.orange),
                backup.1,
            ))
            .child(tile(
                path::DATABASE,
                "DATABASE",
                size(d.database_bytes),
                None,
                format!("{} rows", count(rows)),
            ))
            .into_any_element()
    }

    /// A quiet Copy button for a path.
    fn copy_button(
        &self,
        t: &Arc<Theme>,
        id: &'static str,
        text: &str,
        what: &'static str,
    ) -> AnyElement {
        let text = text.to_owned();
        let copy = self.settings_click(move |app, cx| app.data_copy(text.clone(), what, cx));
        Button::new(t, id, "Copy")
            .on_click(move |e, w, cx| copy(e, w, cx))
            .into_any_element()
    }

    fn data_daemon(&self, t: &Arc<Theme>, d: &DaemonInfo, h: &Health, now: i64) -> AnyElement {
        let c = &t.c;
        let line = |label: &'static str, value: String, mono: bool, copy: Option<AnyElement>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_h(px(30.0))
                .child(
                    div()
                        .w(px(84.0))
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg2))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(c.fg))
                        .when(mono, |e| e.font(t.fonts.mono.clone()).text_size(px(12.0)))
                        .child(value),
                )
                .children(copy)
        };
        let mut starts = div().flex().flex_col();
        for s in &d.starts {
            let (text, tone) = match s.state.as_str() {
                "running" => ("Running now", c.green),
                "crash" => ("Crashed", c.red),
                _ => ("Stopped cleanly", c.fg2),
            };
            starts = starts.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .min_h(px(26.0))
                    .text_size(px(12.5))
                    .child(
                        div()
                            .size(px(7.0))
                            .flex_none()
                            .rounded_full()
                            .bg(hsla(tone)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(c.fg))
                            .child(when(s.started_at)),
                    )
                    .child(
                        div()
                            .text_color(hsla(c.fg2))
                            .child(span(s.stopped_at.unwrap_or(now) - s.started_at)),
                    )
                    .child(
                        div()
                            .w(px(104.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(tone))
                            .child(text),
                    ),
            );
        }
        let restart = self.settings_click(|app, cx| app.settings_ask_restart(cx));
        let rule = || div().h(px(1.0)).my(px(4.0)).bg(hsla(c.line));
        card(t)
            .flex_1()
            .px(px(16.0))
            .py(px(14.0))
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Daemon"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child("takod"),
                    )
                    .child(tag(t, "Running", c.green, true)),
            )
            .children(h.crashed.map(|at| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(t.radii.control))
                    .bg(wash(c.red, 0.12))
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg))
                    .child(Icon::new(path::ALERT, c.red).size(14.0))
                    .child(div().flex_1().min_w_0().child(format!(
                        "The last run crashed ({}). Live sessions are picked up again on start.",
                        when(at)
                    )))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(line("Version", d.version.clone(), false, None))
                    .child(line("Running for", span(now - d.started_at), false, None))
                    .child(line("Process", d.pid.to_string(), true, None))
                    .child(line(
                        "Socket",
                        d.socket.clone(),
                        true,
                        Some(self.copy_button(
                            t,
                            "settings-copy-socket",
                            &d.socket,
                            "the socket path",
                        )),
                    ))
                    .child(line(
                        "Database",
                        d.database.clone(),
                        true,
                        Some(self.copy_button(
                            t,
                            "settings-copy-db",
                            &d.database,
                            "the database path",
                        )),
                    )),
            )
            .child(rule())
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg2))
                    .child("RECENT STARTS"),
            )
            .child(starts)
            .child(div().flex_1())
            .child(rule())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        Button::new(t, "settings-restart", "Restart daemon")
                            .kind(ButtonKind::Secondary)
                            .icon(path::REFRESH)
                            .shortcut(self.keys_of("settings.restart@settings"))
                            .on_click(move |e, w, cx| restart(e, w, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.0))
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child("Live sessions stop, and start again where they were."),
                    ),
            )
            .into_any_element()
    }

    fn data_readers(t: &Arc<Theme>, d: &DaemonInfo, h: &Health) -> AnyElement {
        let c = &t.c;
        let mut list = div().flex().flex_col();
        for r in &d.consumers {
            let label = reader_label(&r.name);
            let state = if r.behind > 0 {
                div()
                    .px(px(7.0))
                    .py(px(1.0))
                    .rounded(px(t.radii.chip))
                    .bg(wash(c.orange, 0.14))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.orange))
                    .child(format!("{} behind", count(r.behind)))
            } else {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c.green))
                    .child(Icon::new(path::CHECK, c.green).size(13.0))
                    .child("Caught up")
            };
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .min_h(px(44.0))
                    .py(px(4.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(c.fg))
                                    .child(label.to_owned()),
                            )
                            .when(label != r.name, |e| {
                                e.child(
                                    div()
                                        .truncate()
                                        .font(t.fonts.mono.clone())
                                        .text_size(px(11.0))
                                        .text_color(hsla(c.fg2))
                                        .child(r.name.clone()),
                                )
                            }),
                    )
                    .child(state),
            );
        }
        let lead = match h.behind {
            0 => "Background jobs that react to what happens. All are up to date.".to_owned(),
            1 => "Background jobs that react to what happens. One is still working through events."
                .to_owned(),
            n => format!(
                "Background jobs that react to what happens. {n} are still working through events."
            ),
        };
        card(t)
            .flex_1()
            .px(px(16.0))
            .py(px(14.0))
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Event readers"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(format!("latest event {}", count(d.latest_seq))),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg2))
                    .child(lead),
            )
            .child(list)
            .child(div().flex_1())
            .child(
                div()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(
                        "After a crash each reader carries on from the last event it handled, \
                         so nothing is handled twice.",
                    ),
            )
            .into_any_element()
    }

    fn data_backups(&self, t: &Arc<Theme>, d: &DaemonInfo, h: &Health, now: i64) -> AnyElement {
        let c = &t.c;
        let export = self.settings_click(|app, cx| app.settings_export(cx));
        let back_up_now = |id: &'static str| {
            let backup = self.settings_click(|app, cx| app.settings_backup(cx));
            Button::new(t, id, "Back up now")
                .kind(ButtonKind::Primary)
                .icon(path::ARCHIVE)
                .shortcut(self.keys_of("settings.backup@settings"))
                .on_click(move |e, w, cx| backup(e, w, cx))
        };
        let head = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.0))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Backups"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(Icon::new(path::FOLDER_OPEN, c.fg2).size(12.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font(t.fonts.mono.clone())
                                    .text_size(px(11.5))
                                    .text_color(hsla(c.fg2))
                                    .child(d.backups_dir.clone()),
                            )
                            .child(self.copy_button(
                                t,
                                "settings-copy-backups",
                                &d.backups_dir,
                                "the backups folder",
                            )),
                    ),
            )
            .child(
                Button::new(t, "settings-export", "Export settings")
                    .kind(ButtonKind::Secondary)
                    .icon(path::DOC)
                    .shortcut(self.keys_of("settings.edit@settings"))
                    .on_click(move |e, w, cx| export(e, w, cx)),
            )
            .when(!d.backups.is_empty(), |e| {
                e.child(back_up_now("settings-backup-now"))
            });
        let mut list = card(t).overflow_hidden().child(head);
        if !d.backups.is_empty() && h.backup_due {
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .bg(wash(c.orange, 0.10))
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg))
                    .child(Icon::new(path::ALERT, c.orange).size(14.0))
                    .child("The newest backup is over a week old. Make a fresh one."),
            );
        }
        if d.backups.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(24.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .child(Icon::new(path::ARCHIVE, c.fg2).size(22.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("No backups yet"),
                    )
                    .child(div().text_size(px(12.5)).text_color(hsla(c.fg2)).child(
                        "A backup is one file holding every project, task, agent and setting.",
                    ))
                    .child(back_up_now("settings-backup-first")),
            );
        }
        let newest = d.backups.iter().map(|b| b.created_at).max();
        let focus = self.settings_ui.row.min(d.backups.len().saturating_sub(1));
        for (i, b) in d.backups.iter().enumerate() {
            let on = i == focus;
            let pick = self.settings_click(move |app, _| app.settings_ui.row = i);
            let restore = self.settings_click(move |app, cx| {
                app.settings_ui.row = i;
                app.settings_restore(cx);
            });
            let delete = self.settings_click(move |app, cx| {
                app.settings_ui.row = i;
                app.settings_delete_backup(cx);
            });
            let mut restore_button = Button::new(t, ("settings-restore", i), "Restore")
                .kind(ButtonKind::Secondary)
                .icon(path::UNDO)
                .on_click(move |e, w, cx| restore(e, w, cx));
            let mut delete_button = Button::new(t, ("settings-delete-backup", i), "Delete")
                .icon(path::DELETE)
                .on_click(move |e, w, cx| delete(e, w, cx));
            if on {
                restore_button = restore_button.shortcut("⏎");
                delete_button = delete_button.shortcut(self.keys_of("settings.remove@settings"));
            }
            list = list.child(
                div()
                    .id(("settings-backup", i))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.0))
                    .gap_y(px(6.0))
                    .min_h(px(46.0))
                    .px(px(16.0))
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .when(on, |e| e.bg(hsla(c.accent_soft)))
                    .cursor_pointer()
                    .on_click(pick)
                    .children(self.settings_ui.reveal.mark(on))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(c.fg))
                                    .child(format!(
                                        "{} · {}",
                                        ago(now, b.created_at),
                                        when(b.created_at)
                                    )),
                            )
                            .when(Some(b.created_at) == newest, |e| {
                                e.child(tag(t, "Latest", c.green, false))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .truncate()
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child(b.name.clone()),
                    )
                    .child(
                        div()
                            .w(px(64.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .font(t.fonts.mono.clone())
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(size(b.bytes)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(restore_button)
                            .child(delete_button),
                    ),
            );
        }
        list.child(
            div()
                .px(px(16.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(hsla(c.line))
                .text_size(px(12.0))
                .text_color(hsla(c.fg2))
                .child(
                    "Restoring replaces everything with the backup and first keeps a copy of \
                     what it replaces. Stop running sessions before you restore.",
                ),
        )
        .into_any_element()
    }

    fn data_store(&self, t: &Arc<Theme>, d: &DaemonInfo) -> AnyElement {
        let c = &t.c;
        let ui = &self.settings_ui;
        let find = self.find_box(
            t,
            &ui.table_find,
            &FindLook {
                id: "settings-table-find",
                hint: "Find a table",
                keycap: "settings.find@settings",
                place: |app, at, extend| {
                    let find = &mut app.settings_ui.table_find;
                    find.caret.place(&find.text, at, extend);
                },
            },
            self.settings_click(|app, _| app.data_find()),
        );
        let total: i64 = d.tables.iter().map(|tb| tb.rows).sum();
        let most = d.tables.iter().map(|tb| tb.rows).max().unwrap_or(0);
        // A log scale, so a table of ten rows still shows beside one of ten thousand.
        #[allow(clippy::cast_precision_loss)]
        let share = |rows: i64| {
            let top = ((most + 1) as f32).ln().max(1.0);
            (((rows + 1) as f32).ln() / top).clamp(0.04, 1.0)
        };
        let tools = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .pr(px(4.0))
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child("What Tako stores"),
            )
            .child(find.w(px(230.0)).flex_none())
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(format!(
                        "{} tables · {} rows · {}",
                        d.tables.len(),
                        count(total),
                        size(d.database_bytes)
                    ))
                    .when(ui.room >= NARROW, |e| {
                        e.child(Kbd::new(t, self.keys_of("settings.refresh@settings")))
                            .child("refresh")
                    }),
            );
        let shown = self.data_tables();
        let mut groups = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(12.0));
        for (area, rows) in &shown {
            let sum: i64 = rows.iter().map(|r| r.rows).sum();
            let mut group = card(t)
                .flex_1()
                .min_w(px(300.0))
                .px(px(14.0))
                .pt(px(10.0))
                .pb(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .pb(px(4.0))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg2))
                        .child(Icon::new(area.glyph(), c.fg2).size(13.0))
                        .child(div().flex_1().child(area.label()))
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(11.0))
                                .child(count(sum)),
                        ),
                );
            // Empty tables fold into one line, unless you are looking for one.
            let searching = !ui.table_find.query().is_empty();
            let empty = rows.iter().filter(|tb| tb.rows == 0).count();
            for tb in rows.iter().filter(|tb| searching || tb.rows > 0) {
                group = group.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_h(px(28.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(hsla(c.fg))
                                        .child(table_label(&tb.name)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font(t.fonts.mono.clone())
                                        .text_size(px(11.0))
                                        .text_color(hsla(c.fg2))
                                        .child(tb.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w(px(64.0))
                                .h(px(4.0))
                                .flex_none()
                                .rounded(px(2.0))
                                .bg(hsla(c.raised2))
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(share(tb.rows)))
                                        .rounded(px(2.0))
                                        .bg(wash(c.accent, 0.8)),
                                ),
                        )
                        .child(
                            div()
                                .w(px(58.0))
                                .flex_none()
                                .flex()
                                .justify_end()
                                .font(t.fonts.mono.clone())
                                .text_size(px(12.0))
                                .text_color(hsla(c.fg))
                                .child(count(tb.rows)),
                        ),
                );
            }
            if !searching && empty > 0 {
                group = group.child(
                    div()
                        .min_h(px(26.0))
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg2))
                        .child(format!(
                            "{empty} empty table{}",
                            if empty == 1 { "" } else { "s" }
                        )),
                );
            }
            groups = groups.child(group);
        }
        if shown.is_empty() {
            groups = groups.child(
                div()
                    .py(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(SharedString::from("No table matches. Try fewer letters.")),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(tools)
            .child(groups)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use tako_proto::setup::{Backup, Consumer, DaemonStart};

    use super::*;

    #[test]
    fn dates_and_sizes_read_plainly() {
        assert_eq!(when(1_797_502_530_000), "17 Dec, 10:15 UTC");
        assert_eq!(when(0), "1 Jan, 00:00 UTC");
        assert_eq!(size(10), "1 KB");
        assert_eq!(size(2_097_152), "2.0 MB");
        assert_eq!(count(13_831), "13,831");
        assert_eq!(count(294), "294");
    }

    #[test]
    fn spans_and_ages_read_in_words() {
        assert_eq!(span(30_000), "under a minute");
        assert_eq!(span(6 * MINUTE), "6 m");
        assert_eq!(span(2 * HOUR + 4 * MINUTE), "2 h 04 m");
        assert_eq!(span(3 * DAY + 5 * HOUR), "3 d 5 h");
        assert_eq!(ago(DAY, DAY - 10), "just now");
        assert_eq!(ago(DAY, DAY - MINUTE), "1 minute ago");
        assert_eq!(ago(10 * DAY, 7 * DAY), "3 days ago");
    }

    #[test]
    fn every_table_takod_makes_has_an_area_and_a_name() {
        for (table, area) in [
            ("task", Area::Work),
            ("task_transition", Area::Work),
            ("check_run", Area::Work),
            ("stage_file", Area::Work),
            ("agent_session", Area::Agents),
            ("transcript_entry", Area::Agents),
            ("message", Area::Messages),
            ("workspace", Area::Projects),
            ("workflow_version", Area::Settings),
            ("keybinding", Area::Settings),
            ("activity_log", Area::Daemon),
            ("a_table_from_the_future", Area::Daemon),
        ] {
            assert_eq!(Area::of(table), area, "{table}");
        }
        assert_eq!(table_label("transcript_entry"), "Transcript lines");
        assert_eq!(table_label("task_note"), "Task note");
        assert_eq!(reader_label("notifier"), "Notifications");
        assert_eq!(reader_label("orchestrator.qa"), "orchestrator.qa");
    }

    #[test]
    fn health_flags_a_crash_a_slow_reader_and_an_old_backup() {
        let now = 100 * DAY;
        let start = |state: &str, at: i64| DaemonStart {
            started_at: at,
            stopped_at: (state != "running").then_some(at + HOUR),
            state: state.into(),
        };
        let reader = |behind: i64| Consumer {
            name: "notifier".into(),
            last_seq: 10,
            behind,
        };
        let backup = |at: i64| Backup {
            created_at: at,
            ..Backup::default()
        };
        let mut d = DaemonInfo {
            starts: vec![start("running", now - HOUR), start("clean", now - DAY)],
            consumers: vec![reader(0), reader(0)],
            backups: vec![backup(now - DAY), backup(now - 30 * DAY)],
            ..DaemonInfo::default()
        };
        let h = Health::of(&d, now);
        assert_eq!((h.behind, h.crashed, h.backup_due), (0, None, false));
        assert_eq!(h.last_backup, Some(now - DAY));

        d.starts = vec![
            start("running", now - HOUR),
            start("crash", now - DAY),
            start("clean", now - 2 * DAY),
        ];
        d.consumers = vec![reader(37), reader(0)];
        d.backups = vec![backup(now - 8 * DAY)];
        let h = Health::of(&d, now);
        assert_eq!((h.behind, h.most_behind, h.backup_due), (1, 37, true));
        assert_eq!(h.crashed, Some(now - DAY + HOUR));

        // An old crash, with a clean run since, is history.
        d.starts = vec![
            start("running", now),
            start("clean", now - DAY),
            start("crash", 0),
        ];
        d.backups.clear();
        let h = Health::of(&d, now);
        assert_eq!((h.crashed, h.last_backup, h.backup_due), (None, None, true));
    }
}
