//! Activity (step 7.9): every `activity_log` entry, newest first, grouped by how long ago it
//! happened, with filters by project, task, agent and kind. It reads takod's `activity.feed`
//! (re-read after every event) and opens the item a row is about: a task's detail, a session's
//! pane or an approval on Needs you.
//!
//! Keys (fixed on this screen; the data model has no `activity` keybinding context yet): j/k or
//! ↓/↑ move, Enter opens, f picks the next kind, p, t and a cycle the project, task and agent
//! filters, Escape clears them, 2 is the Messages tab (later).

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use tako_proto::setup::{Feed, FeedParams};

use self::model::{Actor, Choice, Filters, KINDS, Row, Target};
use crate::app::TakoApp;
use crate::components::feedback::StateView;
use crate::components::icon::{Icon, path};
use crate::components::segmented::Segmented;
use crate::components::{hsla, wash};
use crate::connection::Request;
use crate::keys::{list_step, plain_key};
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// Column widths, after the design's Events table.
const SEQ_W: f32 = 52.0;
const TIME_W: f32 = 46.0;
const WHO_W: f32 = 150.0;
const ACTION_W: f32 = 190.0;
const ENTITY_W: f32 = 170.0;
const GAP: f32 = 10.0;

/// The Activity screen's state.
#[derive(Debug, Default)]
pub(crate) struct ActivityState {
    /// The filters on show.
    pub(crate) filters: Filters,
    /// The selected row, by seq; the first row when it is gone.
    pub(crate) selected: Option<i64>,
    /// takod's last answer for [`Self::asked`].
    pub(crate) feed: Option<Result<Feed, String>>,
    /// The params last sent, while the screen shows.
    pub(crate) asked: Option<FeedParams>,
    /// The filters were set up once (the current project picked).
    opened: bool,
    scroll: ScrollHandle,
}

impl TakoApp {
    /// Whether Activity is what shows.
    pub(crate) fn on_activity(&self) -> bool {
        self.shell.destination == Destination::Activity && !self.on_detail() && !self.on_watch()
    }

    /// Starts or stops reading the feed as Activity comes and goes (called after every move).
    pub(crate) fn activity_sync(&mut self) {
        let wanted = self.shell.destination == Destination::Activity;
        if wanted && self.activity.asked.is_none() {
            if !self.activity.opened {
                self.activity.opened = true;
                self.activity.filters.project = self
                    .current_project()
                    .map(|p| Choice::new(p.id.clone(), p.name.clone()));
            }
            self.activity_ask();
        } else if !wanted && self.activity.asked.is_some() {
            self.activity.asked = None;
            if let Some(c) = &self.control {
                c.send(Request::Feed(None));
            }
        }
    }

    fn activity_ask(&mut self) {
        let params = self.activity.filters.params();
        // Until the connection is up nothing is asked; the next draw asks again.
        let sent = self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Feed(Some(params.clone()))));
        self.activity.asked = sent.then_some(params);
    }

    fn activity_refilter(&mut self, cx: &mut Context<Self>) {
        self.activity.feed = None;
        self.activity.selected = None;
        self.activity_ask();
        cx.notify();
    }

    /// takod's answer for `params`; a stale one (the filters changed since) is dropped.
    pub(crate) fn activity_result(
        &mut self,
        params: &FeedParams,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        if self.activity.asked.as_ref() != Some(params) {
            return;
        }
        self.activity.feed = Some(result);
        cx.notify();
    }

    /// The feed's rows, by group, newest first.
    pub(crate) fn activity_groups(&self) -> Vec<model::Group> {
        match &self.activity.feed {
            Some(Ok(feed)) => model::groups(&feed.entries, feed.now),
            _ => Vec::new(),
        }
    }

    fn activity_rows(&self) -> Vec<Row> {
        self.activity_groups()
            .into_iter()
            .flat_map(|g| g.rows)
            .collect()
    }

    /// The selected row and its place.
    pub(crate) fn activity_selected(&self) -> Option<(usize, Row)> {
        let rows = self.activity_rows();
        let at = self
            .activity
            .selected
            .and_then(|seq| rows.iter().position(|r| r.seq == seq))
            .unwrap_or(0);
        rows.into_iter().nth(at).map(|r| (at, r))
    }

    fn activity_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.activity_rows();
        if rows.is_empty() {
            return;
        }
        let at = self.activity_selected().map_or(0, |(i, _)| i);
        let to = crate::keys::wrap(at, by, rows.len());
        self.activity.selected = rows.get(to).map(|r| r.seq);
        // The list's children are group headings and rows, in order.
        let item = self
            .activity_groups()
            .iter()
            .scan(0usize, |seen, g| {
                let before = *seen;
                *seen += g.rows.len();
                Some((before, g.rows.len()))
            })
            .enumerate()
            .find(|(_, (before, n))| to < before + n)
            .map(|(gi, _)| gi + 1 + to);
        if let Some(item) = item {
            self.activity.scroll.scroll_to_item(item);
        }
        cx.notify();
    }

    /// Enter: the item the selected row is about.
    pub(crate) fn activity_open(&mut self, cx: &mut Context<Self>) {
        let Some((_, row)) = self.activity_selected() else {
            return;
        };
        match row.target {
            Target::Task(key) => self.open_detail(key, cx),
            Target::Session { id, handle } => self.open_session(id, handle, cx),
            Target::Approval(id) => {
                self.go(Destination::NeedsYou, cx);
                self.needs.selected = Some(id);
                cx.notify();
            }
            Target::Nothing("") => self.toast("Nothing to open for this entry".into(), cx),
            Target::Nothing(what) => {
                self.toast(format!("The {what} screen comes in a later step"), cx)
            }
        }
    }

    fn activity_cycle(&mut self, which: char, cx: &mut Context<Self>) {
        let f = &mut self.activity.filters;
        match which {
            'p' => {
                let all: Vec<Choice> = self
                    .store
                    .projects
                    .iter()
                    .map(|p| Choice::new(p.id.clone(), p.name.clone()))
                    .collect();
                f.project = model::cycle(f.project.as_ref(), &all);
            }
            't' => {
                let all: Vec<Choice> = self
                    .store
                    .finder
                    .tasks
                    .iter()
                    .map(|t| {
                        let key = t.label.split_whitespace().next().unwrap_or(&t.label);
                        Choice::new(t.id.clone(), key)
                    })
                    .collect();
                f.task = model::cycle(f.task.as_ref(), &all);
            }
            _ => {
                let all: Vec<Choice> = self
                    .store
                    .finder
                    .agents
                    .iter()
                    .map(|a| Choice::new(a.id.clone(), a.label.clone()))
                    .collect();
                f.agent = model::cycle(f.agent.as_ref(), &all);
            }
        }
        self.activity_refilter(cx);
    }

    fn activity_kind(&mut self, kind: usize, cx: &mut Context<Self>) {
        self.activity.filters.kind = kind;
        self.activity_refilter(cx);
    }

    fn activity_clear(&mut self, cx: &mut Context<Self>) {
        self.activity.filters = Filters::default();
        self.activity_refilter(cx);
    }

    /// A key on Activity; true when it was used.
    pub(crate) fn activity_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        if let Some(by) = list_step(ks) {
            self.activity_move(by, cx);
            return true;
        }
        match key.as_str() {
            "enter" => self.activity_open(cx),
            "f" => {
                self.activity.filters.next_kind();
                self.activity_refilter(cx);
            }
            "p" => self.activity_cycle('p', cx),
            "t" => self.activity_cycle('t', cx),
            "a" => self.activity_cycle('a', cx),
            "escape" if self.activity.filters.any() => self.activity_clear(cx),
            "1" => {}
            "2" => self.toast("Messages come in a later step".into(), cx),
            _ => return false,
        }
        true
    }

    /// The Activity screen.
    pub(crate) fn activity_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.activity_sync();
        let t = Arc::clone(&self.theme);
        let groups = self.activity_groups();
        let shown: usize = groups.iter().map(|g| g.rows.len()).sum();
        let count = match &self.activity.feed {
            Some(Ok(feed)) => {
                let more = if feed.more { "+" } else { "" };
                // The count only: the log's sequence number means nothing on screen.
                format!("{shown}{more} events")
            }
            _ => String::new(),
        };
        let bar = self.activity_bar(&t, count, cx);
        let body = match &self.activity.feed {
            None => StateView::loading(&t, "Reading activity…").into_any_element(),
            Some(Err(e)) => {
                StateView::error(&t, "Can't read activity", e.clone()).into_any_element()
            }
            Some(Ok(_)) if shown == 0 => {
                let hint = if self.activity.filters.any() {
                    "Nothing matches these filters. Press 0 to clear them."
                } else {
                    "Everything agents, takod and you do shows here as it happens."
                };
                StateView::empty(&t, "No activity yet", hint).into_any_element()
            }
            Some(Ok(_)) => self.activity_table(&t, groups, cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn activity_bar(&self, t: &Arc<Theme>, count: String, cx: &mut Context<Self>) -> AnyElement {
        let f = &self.activity.filters;
        let kinds = KINDS.iter().enumerate().fold(
            div().flex().flex_row().items_center().gap(px(4.0)),
            |d, (i, (_, label))| {
                d.child(
                    chip(
                        t,
                        SharedString::from(format!("activity-kind-{i}")),
                        label,
                        f.kind == i,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.activity_kind(i, cx))),
                )
            },
        );
        let pills = [
            ('p', "Project", f.project.as_ref()),
            ('t', "Task", f.task.as_ref()),
            ('a', "Agent", f.agent.as_ref()),
        ]
        .into_iter()
        .fold(
            div().flex().flex_row().items_center().gap(px(6.0)),
            |d, (k, name, choice)| {
                d.child(
                    pill(t, k, name, choice)
                        .on_click(cx.listener(move |app, _, _, cx| app.activity_cycle(k, cx))),
                )
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(20.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        Segmented::new(t, "activity-tabs", ["Events", "Messages"], 0).on_select(
                            |_, _, _| {
                                // The Messages tab is a later step.
                            },
                        ),
                    )
                    .child(div().h(px(18.0)).w(px(1.0)).bg(hsla(t.c.line)))
                    .child(kinds)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg3))
                            .child(count),
                    ),
            )
            .child(pills)
            .into_any_element()
    }

    fn activity_table(
        &self,
        t: &Arc<Theme>,
        groups: Vec<model::Group>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.activity_selected().map(|(_, r)| r.seq);
        let mut list = div()
            .id("activity-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.activity.scroll)
            .px(px(14.0))
            .pt(px(4.0))
            .pb(px(18.0));
        let mut child = 0usize;
        for g in groups {
            list = list.child(group_heading(t, g.label, child == 0));
            child += 1;
            for row in g.rows {
                let on = Some(row.seq) == selected;
                let seq = row.seq;
                let avatar = if row.actor == Actor::Agent {
                    let task = match &row.target {
                        Target::Task(key) => Some(key.as_str()),
                        _ => None,
                    };
                    self.agent_link(
                        format!("activity-agent-{seq}"),
                        &row.who,
                        task,
                        self.agent_avatar(&row.who, 20.0),
                    )
                } else {
                    badge_avatar(t, row.actor)
                };
                list = list.child(event_row(t, &row, avatar, on).on_click(cx.listener(
                    move |app, e: &gpui::ClickEvent, _, cx| {
                        app.activity.selected = Some(seq);
                        cx.notify();
                        if e.click_count() > 1 {
                            app.activity_open(cx);
                        }
                    },
                )));
                child += 1;
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header(t))
            .child(div().flex_1().min_h_0().child(list))
            .into_any_element()
    }
}

fn chip(t: &Theme, id: SharedString, label: &str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(12.0))
        .border_1()
        .cursor_pointer()
        .text_size(px(t.sizes.small))
        .map(|d| {
            if on {
                d.bg(hsla(t.c.accent_soft))
                    .border_color(hsla(t.c.accent_ring))
                    .text_color(hsla(t.c.fg))
                    .font_weight(FontWeight::MEDIUM)
            } else {
                d.bg(hsla(t.c.raised2))
                    .border_color(hsla(t.c.line))
                    .text_color(hsla(t.c.fg2))
                    .hover(|d| d.bg(hsla(t.c.hover)))
            }
        })
        .child(label.to_owned())
}

/// A filter pill: `Project  Shop` when set, a dim `Project: all` when not, with its key.
fn pill(t: &Theme, key: char, name: &str, choice: Option<&Choice>) -> gpui::Stateful<gpui::Div> {
    let on = choice.is_some();
    div()
        .id(SharedString::from(format!("activity-filter-{key}")))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(24.0))
        .pl(px(9.0))
        .pr(px(6.0))
        .rounded(px(t.radii.control))
        .border_1()
        .cursor_pointer()
        .text_size(px(t.sizes.small))
        .map(|d| {
            if on {
                d.bg(hsla(t.c.accent_soft))
                    .border_color(hsla(t.c.accent_ring))
            } else {
                d.border_color(hsla(t.c.line2))
                    .hover(|d| d.bg(hsla(t.c.hover)))
            }
        })
        .child(div().text_color(hsla(t.c.fg3)).child(name.to_owned()))
        .child(
            div()
                .text_color(hsla(if on { t.c.fg } else { t.c.fg2 }))
                .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                .child(choice.map_or_else(|| "All".to_owned(), |c| c.label.clone())),
        )
        .child(
            div()
                .px(px(4.0))
                .rounded(px(4.0))
                .bg(hsla(t.c.raised))
                .font(t.fonts.mono.clone())
                .text_size(px(10.5))
                .text_color(hsla(t.c.fg3))
                .child(key.to_string()),
        )
}

fn cells(t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .px(px(10.0))
        .text_color(hsla(t.c.fg))
}

fn header(t: &Theme) -> impl IntoElement {
    let col = |w: f32, s: &'static str| div().w(px(w)).flex_none().child(s);
    div().px(px(14.0)).child(
        cells(t)
            .py(px(6.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(t.c.fg3))
            .child(col(SEQ_W, "Seq"))
            .child(col(TIME_W, "Time"))
            .child(col(WHO_W, "Who"))
            .child(col(ACTION_W, "Action"))
            .child(div().flex_1().min_w_0().child("What happened"))
            .child(col(ENTITY_W, "Entity")),
    )
}

fn group_heading(t: &Theme, label: &'static str, first: bool) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .pt(px(if first { 10.0 } else { 18.0 }))
        .pb(px(6.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg3))
        .child(label)
        .child(div().flex_1().h(px(1.0)).bg(hsla(t.c.line)))
}

/// The design's `.kd` chip: the action in words, tinted by what it did.
fn action_chip(t: &Theme, action: &str) -> impl IntoElement {
    let c = match model::action_tone(action) {
        "red" => t.c.red,
        "green" => t.c.green,
        "accent" => t.c.accent_fg,
        "blue" => t.c.blue,
        "violet" => t.c.violet,
        "orange" => t.c.orange,
        _ => t.c.gray,
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(18.0))
        .px(px(6.0))
        .max_w_full()
        .overflow_hidden()
        .rounded(px(4.0))
        .bg(wash(c, 0.14))
        .text_color(hsla(c))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().size(px(5.0)).flex_none().rounded_full().bg(hsla(c)))
        .child(div().truncate().child(model::action_label(action)))
}

/// You and takod as ringed circles with an icon; agents get their own avatar (see the caller).
fn badge_avatar(t: &Theme, actor: Actor) -> AnyElement {
    let (c, glyph) = match actor {
        Actor::You => (t.c.accent, path::PERSON),
        _ => (t.c.gray, path::TAKO),
    };
    div()
        .size(px(20.0))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(wash(c, 0.18))
        .border_1()
        .border_color(wash(c, 0.55))
        .child(Icon::new(glyph, c).size(12.0))
        .into_any_element()
}

fn event_row(t: &Theme, row: &Row, avatar: AnyElement, on: bool) -> gpui::Stateful<gpui::Div> {
    let mono = t.fonts.mono.clone();
    let opens = !matches!(row.target, Target::Nothing(_));
    div()
        .id(SharedString::from(format!("activity-row-{}", row.seq)))
        .rounded(px(t.radii.control))
        .border_1()
        .map(|d| {
            if on {
                d.bg(hsla(t.c.accent_soft))
                    .border_color(hsla(t.c.accent_ring))
            } else {
                d.border_color(gpui::transparent_black())
                    .hover(|d| d.bg(hsla(t.c.hover)))
            }
        })
        .when(opens, |d| d.cursor_pointer())
        .child(
            cells(t)
                .min_h(px(36.0))
                .line_height(px(18.0))
                .text_size(px(12.5))
                .child(
                    div()
                        .w(px(SEQ_W))
                        .flex_none()
                        .font(mono.clone())
                        .text_size(px(11.5))
                        .text_color(hsla(t.c.fg3))
                        .child(row.seq.to_string()),
                )
                .child(
                    div()
                        .w(px(TIME_W))
                        .flex_none()
                        .text_color(hsla(t.c.fg2))
                        .child(row.age.clone()),
                )
                .child(
                    div()
                        .w(px(WHO_W))
                        .flex_none()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .overflow_hidden()
                        .child(avatar)
                        .child(div().truncate().child(row.who.clone())),
                )
                .child(
                    div()
                        .w(px(ACTION_W))
                        .flex_none()
                        .flex()
                        .flex_row()
                        .child(action_chip(t, &row.action)),
                )
                .child(div().flex_1().min_w_0().truncate().child(row.text.clone()))
                .child(
                    div()
                        .w(px(ENTITY_W))
                        .flex_none()
                        .truncate()
                        .font(mono)
                        .text_size(px(11.5))
                        .text_color(hsla(if opens { t.c.fg2 } else { t.c.fg3 }))
                        .child(row.entity.clone()),
                ),
        )
}
