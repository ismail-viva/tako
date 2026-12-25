//! The status bar along the window's foot: the key mode, the keys that work here, then
//! mouse support, the daemon's state, live sessions and the version.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div, px, rgb,
};

use super::nav::Destination;
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::store::Link;
use crate::terminal::sessions::Zone;

/// The bar's height.
pub(crate) const HEIGHT: f32 = 28.0;

/// The key mode the pill shows, and its colour.
fn mode(app: &TakoApp) -> (&'static str, Option<u32>) {
    if app.embedded().is_some() {
        ("EDITOR", Some(0x001F_8A3B))
    } else if app.new_task.is_some() {
        ("NEW TASK", Some(0x006B_55D0))
    } else if app.picker.is_some() {
        ("PICK", Some(0x006B_55D0))
    } else if app.palette.is_some() {
        ("COMMAND", Some(0x006B_55D0))
    } else if app.leader.is_some() {
        ("LEADER", Some(0x00B0_6A00))
    } else if app.term_typing() {
        ("INSERT", Some(0x001F_8A3B))
    } else {
        ("NORMAL", None)
    }
}

/// The height of the hints' one line.
const HINT_LINE: f32 = 20.0;

/// The keys that work where the person is, as the design lists them.
pub(crate) fn hints(app: &TakoApp) -> &'static [(&'static str, &'static str)] {
    if app.embedded().is_some() {
        return if cfg!(target_os = "macos") {
            &[("⌘C ⌘V", "copy, paste")]
        } else {
            &[("⌃⇧C ⌃⇧V", "copy, paste")]
        };
    }
    if app.new_task.is_some() {
        return &[
            ("⌘⏎", "create"),
            ("esc", "cancel"),
            ("tab", "next field"),
            ("⌃G", "your editor"),
        ];
    }
    if app.picker.is_some() {
        return &[
            ("j k", "move"),
            ("␣", "select"),
            ("a", "all or none"),
            ("⏎", "open"),
            ("esc", "cancel"),
        ];
    }
    if app.avatar_open() {
        return &[("h j k l", "move"), ("u", "upload"), ("⏎", "done")];
    }
    if app.palette.is_some() {
        return &[("↑ ↓", "move"), ("⏎", "run"), ("esc", "close")];
    }
    if app.on_detail() {
        let tab = app.detail.as_ref().map(|d| d.tab).unwrap_or_default();
        use crate::detail::runs::Tab;
        return match tab {
            Tab::Run => &[
                ("h j k l", "stage"),
                ("{ }", "attempt"),
                ("[ ]", "run"),
                ("J K", "scroll"),
                ("r", "retry"),
                ("⇧R", "reassign"),
                ("v", "turn"),
                ("f", "fit"),
                ("n", "needs you"),
                ("1–5", "tabs"),
            ],
            Tab::Delivery => &[
                ("h j k l", "step"),
                ("J K", "scroll"),
                ("v", "turn"),
                ("f", "fit"),
                ("+ −", "zoom"),
                ("r", "review"),
                ("n", "needs you"),
                ("1–5", "tabs"),
            ],
            Tab::Overview => &[
                ("1–5", "tabs"),
                ("a", "attach"),
                ("w", "watch"),
                ("s", "terminal"),
                ("m", "Markdown"),
                ("⇧W", "rewrite"),
                ("n", "needs you"),
            ],
            Tab::Git => &[
                ("j k", "commit"),
                ("h l", "workspace"),
                ("J K", "file"),
                ("⏎", "its lines"),
                ("y", "copy hash"),
                ("g", "its stage"),
                ("o", "worktree"),
                ("1–5", "tabs"),
            ],
            Tab::Activity => &[
                ("1–5", "tabs"),
                ("f", "filter"),
                ("a", "attach"),
                ("w", "watch"),
                ("s", "terminal"),
                ("n", "needs you"),
            ],
        };
    }
    match app.shell.destination {
        Destination::Dashboard => &[
            ("j k", "move"),
            ("⏎", "open"),
            ("a", "approve"),
            ("c", "changes"),
            ("x", "deny"),
            ("1–9", "pick"),
            ("h l", "day"),
            ("m", "time or tokens"),
            ("⌘P", "commands"),
        ],
        // What a, c and x do depends on what is asked, as the buttons say.
        Destination::NeedsYou => {
            let selected = app.needs_selected();
            let asked = selected
                .as_ref()
                .map(|(_, i)| i.row.as_ref().map(|r| r.approval_type.as_str()));
            let Some(asked) = asked else {
                return &[("⌘P", "commands")];
            };
            match asked {
                // A stuck task has nothing to decide.
                None => &[("j k", "move"), ("⏎", "open task")],
                Some("clarification") => &[
                    ("j k", "move"),
                    ("1–2", "pick"),
                    ("a", "send answer"),
                    ("n", "write"),
                    ("⏎", "open task"),
                ],
                Some("blocker") => &[
                    ("j k", "move"),
                    ("a", "send guidance"),
                    ("c", "acknowledge"),
                    ("n", "write"),
                    ("⏎", "open task"),
                ],
                Some("failure" | "delivered") => &[
                    ("j k", "move"),
                    ("a", "acknowledge"),
                    ("n", "write"),
                    ("⏎", "open task"),
                ],
                Some("permission") => &[
                    ("j k", "move"),
                    ("a", "allow once"),
                    ("x", "deny"),
                    ("n", "write"),
                    ("⏎", "open task"),
                ],
                _ => &[
                    ("j k", "move"),
                    ("a", "approve"),
                    ("c", "changes"),
                    ("x", "reject"),
                    ("n", "write"),
                    ("⏎", "open task"),
                ],
            }
        }
        Destination::Tasks if app.tasks.view == crate::tasks::model::View::List => &[
            ("j k", "task"),
            ("⏎", "open"),
            ("v", "board"),
            ("/", "filter"),
            ("n", "new task"),
        ],
        Destination::Tasks => &[
            ("h l", "column"),
            ("j k", "card"),
            ("⏎", "open"),
            ("v", "list"),
            ("/", "filter"),
            ("drag", "move"),
        ],
        Destination::Inbox => &[
            ("j k", "item"),
            ("a", "approve"),
            ("b", "backlog"),
            ("x", "reject"),
            ("d", "duplicate"),
            ("⇧W", "rewrite"),
            ("⏎", "open"),
        ],
        Destination::Sessions if app.term_typing() => {
            if cfg!(target_os = "macos") {
                &[("⌃␣", "Normal mode"), ("⌘C ⌘V", "copy, paste")]
            } else {
                &[("⌃␣", "Normal mode"), ("⌃⇧C ⌃⇧V", "copy, paste")]
            }
        }
        Destination::Sessions if app.sessions.zone == Zone::Modes => &[
            ("h l", "button"),
            ("j k", "sessions"),
            ("⏎", "open"),
            ("i", "insert"),
            ("⌃U ⌃D", "scroll"),
        ],
        Destination::Sessions if app.pane_reading() => &[
            ("j k", "scroll"),
            ("g g", "first"),
            ("⇧G", "newest"),
            ("f", "filter"),
            ("/", "search"),
            ("⏎", "show or fold"),
            ("e", "next failure"),
            ("w", "terminals"),
        ],
        Destination::Sessions => &[
            ("i", "insert"),
            ("w", "watch or attach"),
            ("⌃U ⌃D", "scroll"),
            ("h l", "session"),
            ("j k", "buttons"),
            ("⏎", "attach or detach"),
            ("o", "only this"),
            ("/", "find"),
        ],
        Destination::Activity => &[
            ("j k", "event"),
            ("⏎", "open"),
            ("z a", "details"),
            ("f", "kind"),
            ("s", "status"),
            ("p t a", "project, task, agent"),
            ("m", "minimal"),
            ("/", "search"),
            ("y", "copy"),
            ("⌘P", "commands"),
        ],
        Destination::Usage => &[
            ("1–4", "measure"),
            ("r", "range"),
            ("p w a m", "filters"),
            ("v", "list"),
            ("b", "group"),
            ("j k", "row"),
            ("⏎", "open"),
            ("c", "prices"),
            ("e", "export"),
            ("⌘P", "commands"),
        ],
        Destination::Projects => match app.projects_ui.tab {
            crate::projects::Tab::Overview => &[
                ("j k", "project"),
                ("t", "next tab"),
                ("a", "add project"),
                ("w", "add workspace"),
                ("e", "edit"),
                ("+ −", "tasks at once"),
                ("[ ]", "workspace"),
                ("v", "verify"),
                ("r", "agent row"),
                ("1–9", "agent"),
                ("x", "archive"),
            ],
            crate::projects::Tab::Sources => &[
                ("j k", "source"),
                ("[ ]", "project"),
                ("t", "next tab"),
                ("n", "new source"),
                ("e", "edit"),
                ("p", "preview import"),
                ("x", "archive"),
            ],
            crate::projects::Tab::Delivery => &[
                ("j k", "row"),
                ("⏎", "change"),
                ("[ ]", "project"),
                ("t", "next tab"),
            ],
        },
        Destination::Agents => &[
            ("j k", "agent"),
            ("1–5", "section"),
            ("a", "avatar"),
            ("c", "colour"),
            ("n", "new agent"),
            ("e", "edit"),
            ("d", "disable"),
            ("x", "archive"),
            ("b", "reset a built-in one"),
        ],
        Destination::Settings => &[("j k", "section"), ("⌘P", "commands")],
    }
}

impl TakoApp {
    pub(crate) fn status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let (label, fill) = mode(self);
        let pill = div()
            .px(px(7.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(fill.map_or(hsla(c.accent), |f| rgb(f).into()))
            .text_color(gpui::white())
            .font(t.fonts.mono.clone())
            .text_size(px(10.5))
            .font_weight(FontWeight::BOLD)
            .child(label);
        let mut row = div()
            .h(px(HEIGHT))
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .bg(t.glass.bar(c.win))
            .border_t_1()
            .border_color(hsla(c.line))
            .text_size(px(11.5))
            .text_color(hsla(c.fg2))
            .child(pill);
        // The leader works in none of these.
        let taken = self.field_edit.is_some()
            || self.new_task.is_some()
            || self.palette.is_some()
            || self.picker.is_some()
            || self.term_typing();
        if !taken {
            row = row.children(self.leader_button("status-leader", cx));
        }
        let mac = cfg!(target_os = "macos");
        // The hints take the room that is left: in a narrow window they pushed the daemon's
        // state and the session count off the edge. One that doesn't fit whole wraps to a
        // second line, which is out of sight, so no hint is ever cut in half.
        let mut shown = div()
            .flex_1()
            .min_w_0()
            .h(px(HINT_LINE))
            .overflow_hidden()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.0))
            .gap_y(px(HINT_LINE));
        for (keys, what) in hints(self) {
            let keys = if mac {
                (*keys).to_owned()
            } else {
                keys.replace('⌘', "⌃")
            };
            shown = shown.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .flex_none()
                    .h(px(HINT_LINE))
                    .child(Kbd::new(t, keys))
                    .child(*what),
            );
        }
        let (dot, daemon) = match &self.store.link {
            Link::Live { .. } => (c.green, "daemon"),
            Link::Connecting => (c.orange, "connecting"),
            _ => (c.red, "daemon offline"),
        };
        let live = self
            .store
            .finder
            .rows
            .iter()
            .filter(|r| crate::store::session_is_live(&r.status))
            .count();
        row.child(shown)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .flex_none()
                    .child(Icon::new(path::MOUSE, c.fg3).size(13.0))
                    .child("Mouse and keys"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .flex_none()
                    .child(div().size(px(7.0)).rounded_full().bg(hsla(dot)))
                    .child(daemon),
            )
            .child(div().flex_none().child(if live == 1 {
                "1 live session".to_owned()
            } else {
                format!("{live} live sessions")
            }))
            .child(
                div()
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_color(hsla(c.fg3))
                    .child(format!("tako {}", env!("CARGO_PKG_VERSION"))),
            )
            .into_any_element()
    }
}
