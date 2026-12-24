//! Settings part two: Agent CLIs, Keybindings, Themes, and Data and daemon. Sessions and
//! terminal and Watch and transcripts are plain setting rows (see [`super::model::groups`]).

use std::path::Path;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::json;
use tako_proto::setup::{AdapterCodeParams, DaemonInfo};

use super::model::{self, Adapter, Form, Scope};
use crate::agents::{pill, setcard, srow};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::toggle::Toggle;
use crate::components::{hsla, wash};
use crate::connection::{Request, SetupCall};
use crate::keys::plain_key;
use crate::projects::section_title;
use crate::selection::SelectText as _;
use crate::theme::{Appearance, Theme};

/// The agent CLIs Tako ships (their rows can be reset).
pub(crate) const BUILTIN_CLIS: [&str; 6] = ["claude", "codex", "gemini", "opencode", "omp", "pi"];

impl TakoApp {
    pub(super) fn settings_adapters(&self) -> Vec<Adapter> {
        let mut all = self
            .store
            .setup
            .as_deref()
            .map(model::adapters)
            .unwrap_or_default();
        all.retain(|a| self.show_archived || !a.archived);
        // As the list shows them: Tako's own first, then yours, less what the filter hides.
        let query = self.settings_ui.cli_filter.trim().to_lowercase();
        all.retain(|a| {
            query.is_empty()
                || a.name.to_lowercase().contains(&query)
                || a.code.to_lowercase().contains(&query)
        });
        all.sort_by_key(|a| !BUILTIN_CLIS.contains(&a.code.as_str()));
        all
    }

    pub(crate) fn chosen_adapter(&self) -> Option<Adapter> {
        let all = self.settings_adapters();
        let id = self.settings_ui.adapter.as_deref();
        all.iter()
            .find(|a| Some(a.id.as_str()) == id)
            .or_else(|| all.first())
            .cloned()
    }

    pub(super) fn settings_test_adapter(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.chosen_adapter() {
            self.toast(format!("Starting {} --version…", a.code), cx);
            self.projects_send(
                SetupCall::TestAdapter(AdapterCodeParams { code: a.code }),
                cx,
            );
        }
    }

    pub(super) fn adapter_form(&self, duplicate: bool) -> Option<Form> {
        let a = self.chosen_adapter();
        match (duplicate, a) {
            (true, Some(a)) => Some(Form::new_adapter(Some(&a))),
            (false, Some(a)) => Some(Form::edit_adapter(&a)),
            _ => None,
        }
    }

    pub(super) fn reset_adapter(&self) -> Option<SetupCall> {
        self.chosen_adapter()
            .filter(|a| BUILTIN_CLIS.contains(&a.code.as_str()))
            .map(|a| SetupCall::ResetAdapter(AdapterCodeParams { code: a.code }))
    }

    fn settings_themes(&self) -> Vec<Arc<Theme>> {
        self.themes.all().to_vec()
    }

    /// Uses `name`: as the light or dark theme when following the system, else as the theme.
    pub(super) fn settings_apply_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(theme) = self.themes.get(name).cloned() else {
            return;
        };
        let follow = self.look_choice().follow_system;
        let key = match (follow, theme.appearance) {
            (true, Appearance::Light) => "ui.theme_light",
            (true, Appearance::Dark) => "ui.theme_dark",
            (false, _) => "ui.theme",
        };
        self.projects_send(model::set(key, &Scope::Global, json!(name)), cx);
    }

    pub(super) fn settings_apply_focused_theme(&mut self, cx: &mut Context<Self>) {
        let all = self.settings_themes();
        if let Some(t) = all.get(self.settings_ui.row.min(all.len().saturating_sub(1))) {
            let name = t.name.clone();
            self.settings_apply_theme(&name, cx);
        }
    }

    pub(super) fn settings_follow_system(&mut self, on: bool, cx: &mut Context<Self>) {
        self.projects_send(
            model::set("ui.follow_system", &Scope::Global, json!(on)),
            cx,
        );
    }

    pub(super) fn look_choice(&self) -> crate::theme::Choice {
        self.store
            .look
            .as_ref()
            .map(|l| l.choice.clone())
            .unwrap_or_default()
    }

    /// Reads takod's status again the next time Data and daemon shows.
    pub(crate) fn settings_refresh_daemon(&mut self) {
        self.settings_ui.daemon_asked = false;
    }

    /// Asks takod for its status once per visit to Data and daemon.
    pub(super) fn settings_ask_daemon(&mut self) {
        if self.settings_ui.daemon_asked {
            return;
        }
        let sent = self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Daemon));
        self.settings_ui.daemon_asked = sent;
    }

    fn daemon_info(&self) -> Option<&DaemonInfo> {
        match &self.store.daemon {
            Some(Ok(d)) => Some(d),
            _ => None,
        }
    }

    pub(super) fn settings_backup(&mut self, cx: &mut Context<Self>) {
        self.projects_send(SetupCall::Backup, cx);
    }

    /// Restores the focused backup; the first press asks for a second.
    pub(super) fn settings_restore(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self
            .daemon_info()
            .and_then(|d| d.backups.get(self.settings_ui.row).cloned())
        else {
            self.toast("No backup to restore yet: press b to make one".into(), cx);
            return;
        };
        self.ask(
            crate::confirm::Confirm {
                title: format!("Restore {}?", b.name).into(),
                body: "Every project, task, agent and setting is replaced with this backup. \
                       Make a backup first (b) if you may want today's data back."
                    .into(),
                label: "Restore backup".into(),
                danger: true,
                action: crate::confirm::ConfirmAction::RestoreBackup { path: b.path },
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

    pub(super) fn settings_restart(&mut self, cx: &mut Context<Self>) {
        let sent = self
            .control
            .as_ref()
            .is_some_and(crate::connection::Control::restart);
        if sent {
            self.settings_ui.daemon_asked = false;
            self.toast("Restarting takod…".into(), cx);
        }
    }

    /// Themes: follow the system, and a card for each theme with a small preview.
    pub(super) fn settings_themes_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let choice = self.look_choice();
        let weak = self.settings_ui.weak.clone();
        let follow =
            Toggle::new(t, "settings-follow", choice.follow_system).on_toggle(move |on, _, cx| {
                if let Some(this) = &weak {
                    let _gone = this.update(cx, |app, cx| app.settings_follow_system(on, cx));
                }
            });
        let name = |n: &str| {
            self.themes
                .get(n)
                .map_or_else(|| n.to_owned(), |t| t.display_name.clone())
        };
        let current = if choice.follow_system {
            format!(
                "{} in light mode, {} in dark",
                name(&choice.theme_light),
                name(&choice.theme_dark)
            )
        } else {
            name(&choice.theme)
        };
        let top = setcard(t)
            .child(srow(
                t,
                "Follow system appearance",
                "Pick a light and a dark theme below",
                "",
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(Kbd::new(t, "s"))
                    .child(follow)
                    .into_any_element(),
                false,
            ))
            .child(srow(
                t,
                "Current",
                "Click a theme to use it",
                "",
                div()
                    .text_color(hsla(c.fg))
                    .child(current)
                    .into_any_element(),
                true,
            ));
        let mut grid = div().flex().flex_row().flex_wrap().gap(px(12.0));
        let all = self.settings_themes();
        let focus = self.settings_ui.row.min(all.len().saturating_sub(1));
        for (i, th) in all.iter().enumerate() {
            let used = if choice.follow_system {
                th.name == choice.theme_light || th.name == choice.theme_dark
            } else {
                th.name == choice.theme
            };
            let n = th.name.clone();
            let pick = self.settings_click(move |app, cx| {
                app.settings_ui.row = i;
                app.settings_apply_theme(&n, cx);
            });
            grid = grid.child(
                div()
                    .child(theme_card(t, th, i, used, i == focus, pick))
                    .children(self.settings_ui.reveal.mark(i == focus)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(top)
            .child(section_title(t, "Themes", "built-in and your own", ""))
            .child(grid)
            .into_any_element()
    }

    /// Data and daemon: takod, its event readers, backups and the tables.
    pub(super) fn settings_data_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let d = match &self.store.daemon {
            None => return StateView::loading(t, "Asking takod…").into_any_element(),
            Some(Err(e)) => {
                return StateView::empty(t, "Can't read takod's status", e).into_any_element();
            }
            Some(Ok(d)) => d,
        };
        let line = |label: &str, value: String, mono: bool| {
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .py(px(5.0))
                .child(
                    div()
                        .w(px(84.0))
                        .flex_none()
                        .text_color(hsla(c.fg2))
                        .child(label.to_owned()),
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
        };
        let mut starts = div().flex().flex_col();
        for s in &d.starts {
            let tone = match s.state.as_str() {
                "running" => c.green,
                "crash" => c.red,
                _ => c.gray,
            };
            starts = starts.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .py(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(when(s.started_at)),
                    )
                    .child(pill(t, &s.state, tone)),
            );
        }
        let restart = self.settings_click(|app, cx| app.settings_restart(cx));
        let daemon = card(t)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .pb(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Daemon"),
                    )
                    .child(pill(t, "Running", c.green)),
            )
            .child(line("Version", d.version.clone(), false))
            .child(line("PID", d.pid.to_string(), true))
            .child(line("Socket", d.socket.clone(), true))
            .child(line(
                "Database",
                format!("{} · {}", d.database, size(d.database_bytes)),
                true,
            ))
            .child(line("Started", when(d.started_at), false))
            .child(line("Sessions", format!("{} live", d.live_sessions), false))
            .child(
                div()
                    .pt(px(8.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c.fg3))
                    .child("Recent starts"),
            )
            .child(starts)
            .child(
                div().pt(px(8.0)).flex().flex_row().child(
                    Button::new(t, "settings-restart", "Restart daemon")
                        .kind(ButtonKind::Secondary)
                        .shortcut("⇧R")
                        .on_click(move |e, w, cx| restart(e, w, cx)),
                ),
            );
        let mut readers = card(t).child(
            div()
                .pb(px(6.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg))
                .child("Event readers"),
        );
        readers = readers.child(
            div()
                .flex()
                .flex_row()
                .py(px(4.0))
                .text_size(px(11.5))
                .text_color(hsla(c.fg3))
                .child(div().flex_1().child("Reader"))
                .child(div().w(px(70.0)).child("Seq"))
                .child(div().w(px(60.0)).child("Behind")),
        );
        for r in &d.consumers {
            readers = readers.child(
                div()
                    .flex()
                    .flex_row()
                    .py(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .font(t.fonts.mono.clone())
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg))
                            .child(r.name.clone()),
                    )
                    .child(
                        div()
                            .w(px(70.0))
                            .text_color(hsla(c.fg2))
                            .child(r.last_seq.to_string()),
                    )
                    .child(
                        div()
                            .w(px(60.0))
                            .text_color(hsla(if r.behind > 0 { c.orange } else { c.fg2 }))
                            .child(r.behind.to_string()),
                    ),
            );
        }
        readers = readers.child(
            div()
                .pt(px(8.0))
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.fg3))
                .child(
                    "After a crash each reader replays the activity log from its last seq, so \
                     no event is handled twice.",
                ),
        );
        let backup = self.settings_click(|app, cx| app.settings_backup(cx));
        let restore = self.settings_click(|app, cx| app.settings_restore(cx));
        let export = self.settings_click(|app, cx| app.settings_export(cx));
        let mut backups = setcard(t);
        if d.backups.is_empty() {
            backups = backups.child(
                div()
                    .py(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child("No backups yet."),
            );
        }
        let focus = self.settings_ui.row.min(d.backups.len().saturating_sub(1));
        for (i, b) in d.backups.iter().enumerate() {
            let pick = self.settings_click(move |app, _| app.settings_ui.row = i);
            backups = backups.child(
                div()
                    .id(("settings-backup", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(9.0))
                    .px(px(6.0))
                    .rounded(px(t.radii.control))
                    .when(i == focus, |e| e.bg(hsla(c.accent_soft)))
                    .when(i + 1 < d.backups.len(), |e| {
                        e.border_b_1().border_color(hsla(c.line))
                    })
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font(t.fonts.mono.clone())
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg))
                            .child(b.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(format!("{} · {}", when(b.created_at), size(b.bytes))),
                    )
                    .children(self.settings_ui.reveal.mark(i == focus)),
            );
        }
        let backup_buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                Button::new(t, "settings-backup-now", "Back up now")
                    .kind(ButtonKind::Primary)
                    .shortcut("b")
                    .on_click(move |e, w, cx| backup(e, w, cx)),
            )
            .child(
                Button::new(t, "settings-restore", "Restore")
                    .kind(ButtonKind::Secondary)
                    .shortcut("↵")
                    .disabled(d.backups.is_empty())
                    .on_click(move |e, w, cx| restore(e, w, cx)),
            )
            .child(div().flex_1())
            .child(
                Button::new(t, "settings-export", "Export settings")
                    .kind(ButtonKind::Secondary)
                    .shortcut("x")
                    .on_click(move |e, w, cx| export(e, w, cx)),
            );
        let mut tables = setcard(t);
        let n = d.tables.len();
        for (i, tb) in d.tables.iter().enumerate() {
            tables = tables.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .py(px(6.0))
                    .when(i + 1 < n, |e| e.border_b_1().border_color(hsla(c.line)))
                    .child(
                        div()
                            .w(px(200.0))
                            .flex_none()
                            .font(t.fonts.mono.clone())
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg))
                            .child(tb.name.clone()),
                    )
                    .child(
                        div()
                            .w(px(80.0))
                            .flex_none()
                            .text_color(hsla(c.fg2))
                            .child(tb.rows.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(table_use(&tb.name)),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(12.0))
                    .child(daemon)
                    .child(readers),
            )
            .child(section_title(
                t,
                "Backups",
                "copies of the whole database",
                "",
            ))
            .child(backups)
            .child(backup_buttons)
            .child(
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child(format!(
                        "Backups are kept in {}. Restoring keeps a copy of what it replaces; \
                         stop running sessions first.",
                        d.backups_dir
                    )),
            )
            .child(section_title(t, "Everything Tako stores", "", ""))
            .child(tables)
            .into_any_element()
    }
}

/// A recorded keystroke as the keybinding table writes it (`cmd-shift-k`, `T`, `escape`).
/// Off macOS, Ctrl is written as `cmd` so the row works on every platform.
pub(crate) fn stroke(ks: &Keystroke) -> Option<String> {
    let m = ks.modifiers;
    let key = ks.key.to_lowercase();
    if matches!(
        key.as_str(),
        "shift" | "control" | "alt" | "platform" | "function" | ""
    ) {
        return None;
    }
    let mac = cfg!(target_os = "macos");
    let cmd = if mac { m.platform } else { m.control };
    let ctrl = mac && m.control;
    if !cmd && !ctrl && !m.alt {
        return plain_key(ks);
    }
    let mut parts = Vec::new();
    if cmd {
        parts.push("cmd");
    }
    if ctrl {
        parts.push("ctrl");
    }
    if m.alt {
        parts.push("alt");
    }
    if m.shift {
        parts.push("shift");
    }
    parts.push(&key);
    Some(parts.join("-"))
}

fn card(t: &Arc<Theme>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}

/// A theme's card: a small window in its colours, its name and whether it's light or dark.
fn theme_card(
    t: &Arc<Theme>,
    th: &Theme,
    i: usize,
    used: bool,
    focused: bool,
    pick: crate::agents::OnClick,
) -> AnyElement {
    let c = &t.c;
    let p = &th.c;
    let bar = |w: f32, color| div().h(px(4.0)).w(px(w)).rounded(px(2.0)).bg(hsla(color));
    let preview = div()
        .flex()
        .flex_row()
        .h(px(96.0))
        .w(px(168.0))
        .rounded(px(8.0))
        .overflow_hidden()
        .border_1()
        .border_color(hsla(p.line))
        .child(
            div()
                .w(px(46.0))
                .h_full()
                .bg(hsla(p.side))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .p(px(7.0))
                .child(bar(26.0, p.accent))
                .child(bar(30.0, p.fg3))
                .child(bar(22.0, p.fg3)),
        )
        .child(
            div()
                .flex_1()
                .h_full()
                .bg(hsla(p.content))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(8.0))
                .child(bar(70.0, p.fg))
                .child(bar(50.0, p.fg2))
                .child(
                    div()
                        .mt(px(2.0))
                        .h(px(30.0))
                        .rounded(px(5.0))
                        .bg(hsla(p.raised))
                        .border_1()
                        .border_color(hsla(p.line))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(6.0))
                        .child(div().size(px(6.0)).rounded_full().bg(hsla(p.green)))
                        .child(div().size(px(6.0)).rounded_full().bg(hsla(p.orange)))
                        .child(div().size(px(6.0)).rounded_full().bg(hsla(p.blue))),
                ),
        );
    let base = match th.appearance {
        Appearance::Light => "Light",
        Appearance::Dark => "Dark",
    };
    div()
        .id(("settings-theme", i))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(6.0))
        .rounded(px(12.0))
        .border_2()
        .border_color(if used {
            hsla(c.accent)
        } else if focused {
            wash(c.accent, 0.4)
        } else {
            wash(c.accent, 0.0)
        })
        .cursor_pointer()
        .on_click(pick)
        .child(preview)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(2.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.fg))
                        .child(th.display_name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(base),
                ),
        )
        .into_any_element()
}

/// Unix ms as a short UTC date and time.
fn when(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let name = usize::try_from(month - 1)
        .ok()
        .and_then(|m| MONTHS.get(m))
        .copied()
        .unwrap_or("?");
    format!(
        "{day} {name} {year}, {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}

fn size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let b = bytes as f64;
    if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

/// Where a table shows up in the app.
fn table_use(name: &str) -> &'static str {
    match name {
        "activity_log" => "Activity, and every event reader",
        "agent" => "Agents",
        "approval" => "Needs you",
        "cli_adapter" => "Settings, Agent CLIs",
        "keybinding" => "Settings, Keybindings",
        "message" | "message_delivery" => "Inbox and agent messages",
        "project" | "workspace" => "Projects",
        "prompt_template" => "Settings, Prompt templates",
        "session" => "Sessions",
        "setting" => "Settings",
        "task" | "work_item" => "Tasks",
        "theme" => "Settings, Themes",
        "daemon_instance" => "This pane's recent starts",
        "event_consumer" => "This pane's event readers",
        "transcript_entry" => "Watch mode",
        _ => "Used by takod",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_as_utc() {
        assert_eq!(when(1_797_502_530_000), "17 Dec 2026, 10:15 UTC");
        assert_eq!(when(0), "1 Jan 1970, 00:00 UTC");
    }

    #[test]
    fn sizes_read_in_kb_or_mb() {
        assert_eq!(size(10), "1 KB");
        assert_eq!(size(2_097_152), "2.0 MB");
    }

    #[test]
    fn the_builtin_clis_match_the_seed() {
        let seed = include_str!("../../../tako-db/seed/cli_adapters.toml");
        let codes: Vec<&str> = seed
            .lines()
            .filter_map(|l| l.strip_prefix("code = \""))
            .filter_map(|l| l.strip_suffix('"'))
            .collect();
        assert_eq!(codes, BUILTIN_CLIS);
    }

    #[test]
    fn contexts_read_as_words() {
        assert_eq!(super::super::keymap::place_label("global"), "Everywhere");
        assert_eq!(super::super::keymap::place_label("task_list"), "Task list");
        assert_eq!(super::super::keymap::place_label("watch"), "Watch");
    }
}
