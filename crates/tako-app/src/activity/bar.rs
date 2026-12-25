//! The head of Activity: the search and how much shows, a card for each way things come out, the
//! kinds, and the project, task and agent. A filter's key picks its next value and a click opens
//! the list of them.

use std::ops::Range;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, CursorStyle, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, anchored, deferred, div, point, px, uniform_list,
};

use super::model::{Choice, Filters, Item, KINDS, Outcome, Tally};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::icon::{Icon, path};
use crate::components::segmented::Segmented;
use crate::components::{hsla, pop_shadow, wash};
use crate::shell::nav::Destination;
use crate::theme::Theme;
use crate::usage::card;

/// The widest the page's content gets.
const PAGE_W: f32 = 1360.0;
/// How tall one option of a list is, and the list at most.
const OPTION_H: f32 = 28.0;
const MENU_H: f32 = 336.0;

/// How the page fits the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    /// The page's width.
    w: f32,
    /// The window's height.
    h: f32,
}

impl Layout {
    pub(super) fn of(w: f32, h: f32) -> Self {
        Self { w, h }
    }

    /// Rows put what was beside the sentence under it, and the search gets its own line.
    pub(super) fn small(self) -> bool {
        self.w < 640.0
    }

    /// The head scrolls away with the rows: fixed, it would leave them too little room.
    pub(super) fn scrolls(self) -> bool {
        self.small() || self.h < 640.0
    }

    /// The kinds have a line of their own; else they are a list like the other filters.
    fn tabs(self) -> bool {
        self.w >= 1130.0
    }

    /// How many cards stand on each line.
    fn cards(self) -> &'static [usize] {
        match self.w {
            w if w >= 720.0 => &[5],
            w if w >= 420.0 => &[2, 3],
            w if w >= 280.0 => &[2, 2, 1],
            _ => &[1; 5],
        }
    }

    fn side(self) -> f32 {
        match self.w {
            w if w >= 960.0 => 28.0,
            w if w >= 640.0 => 20.0,
            _ => 16.0,
        }
    }

    /// A box as wide as the page's content, with its margins.
    pub(super) fn page(self) -> Div {
        let side = self.side().max((self.w - PAGE_W) / 2.0);
        div().w_full().px(px(side))
    }
}

/// A filter that is a choice from a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    /// The kind (f).
    Kind,
    /// The project (p).
    Project,
    /// The task (t).
    Task,
    /// The agent (g).
    Agent,
}

impl Pick {
    fn label(self) -> &'static str {
        match self {
            Self::Kind => "Kind",
            Self::Project => "Project",
            Self::Task => "Task",
            Self::Agent => "Agent",
        }
    }

    /// The command that steps through its values.
    fn command(self) -> &'static str {
        match self {
            Self::Kind => "activity.kind@activity",
            Self::Project => "activity.project@activity",
            Self::Task => "activity.task@activity",
            Self::Agent => "activity.agent@activity",
        }
    }

    /// What is chosen, but for the kind, which is an index.
    pub(super) fn chosen(self, f: &Filters) -> Option<&Choice> {
        match self {
            Self::Kind => None,
            Self::Project => f.project.as_ref(),
            Self::Task => f.task.as_ref(),
            Self::Agent => f.agent.as_ref(),
        }
    }

    /// The chosen value, by id and by name.
    fn value(self, f: &Filters) -> Option<(String, String)> {
        if self == Self::Kind {
            return KINDS
                .get(f.kind)
                .filter(|k| !k.key.is_empty())
                .map(|k| (k.key.to_owned(), k.label.to_owned()));
        }
        self.chosen(f).map(|c| (c.id.clone(), c.label.clone()))
    }
}

impl TakoApp {
    /// Everything above the rows.
    pub(super) fn activity_head(
        &self,
        layout: Layout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let small = layout.small();
        layout
            .page()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(if small { 12.0 } else { 16.0 }))
            .pt(px(if small { 14.0 } else { 20.0 }))
            .pb(px(16.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(self.activity_title(small, cx))
            .when(small, |d| d.child(self.activity_search_field(true, cx)))
            .child(self.activity_cards(layout, cx))
            .when(layout.tabs(), |d| d.child(self.activity_tabs(cx)))
            .child(self.activity_scope(layout, window, cx))
            .into_any_element()
    }

    /// The page's name and its two tabs, which Usage has at the same place.
    pub(crate) fn activity_pages(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let on_usage = self.shell.destination == Destination::Usage;
        let this = cx.entity().downgrade();
        let tabs = Segmented::new(
            t,
            "activity-pages",
            ["Activity", "Usage"],
            usize::from(on_usage),
        )
        .on_select(move |i, _, cx| {
            let to = [Destination::Activity, Destination::Usage][i.min(1)];
            let _gone = this.update(cx, |app, cx| app.go(to, cx));
        });
        let key = if on_usage {
            "usage.next_tab@usage"
        } else {
            "activity.next_tab@activity"
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .flex_none()
                    .text_size(px(20.0))
                    .line_height(px(28.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Activity"),
            )
            .child(tabs)
            .children(
                self.key_hint(key)
                    .map(|k| div().ml(px(-6.0)).child(Kbd::new(t, k))),
            )
    }

    fn activity_title(&self, small: bool, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let a = &self.activity;
        let n = a
            .items
            .iter()
            .filter(|i| matches!(i, Item::Row { .. }))
            .count();
        let count = match &a.feed {
            Some(Ok(f)) => {
                let more = if f.more { "+" } else { "" };
                format!("{n}{more} {}", if n == 1 { "event" } else { "events" })
            }
            _ => String::new(),
        };
        let this = cx.entity().downgrade();
        let levels = Segmented::new(
            t,
            "activity-level",
            ["Everything", "Minimal"],
            usize::from(a.filters.minimal),
        )
        .on_select(move |i, _, cx| {
            let _gone = this.update(cx, |app, cx| app.activity_minimal(i == 1, cx));
        });
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            // With no room for them beside it, the levels go under the title.
            .when(small, |d| d.flex_wrap().gap_y(px(8.0)))
            .child(self.activity_pages(cx))
            .child(
                div()
                    .flex_grow(1.0)
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg3))
                    .child(count),
            )
            .when(!small, |d| d.child(self.activity_search_field(false, cx)))
            .child(levels)
            .when(!small, |d| {
                d.child(div().ml(px(-4.0)).child(Kbd::new(t, self.keys_of("activity.minimal@activity"))))
            })
    }

    fn activity_search_field(&self, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let (typing, text) = (self.activity.typing, &self.activity.filters.search);
        let shown: SharedString = match (typing, text.is_empty()) {
            (true, _) => format!("{text}▏").into(),
            (false, true) => "Search activity".into(),
            (false, false) => text.clone().into(),
        };
        div()
            .id("activity-search")
            .debug_selector(|| "activity-search".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .map(|d| if wide { d.w_full() } else { d.w(px(250.0)) })
            .h(px(if wide { 36.0 } else { 30.0 }))
            .pl(px(10.0))
            .pr(px(8.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(hsla(if typing || !text.is_empty() {
                c.accent_ring
            } else {
                c.line2
            }))
            .bg(hsla(c.raised))
            .cursor(CursorStyle::IBeam)
            .text_size(px(12.5))
            .on_click(cx.listener(|app, _, _, cx| app.activity_search(cx)))
            .child(Icon::new(path::SEARCH, c.fg3).size(14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(if text.is_empty() && !typing {
                        c.fg3
                    } else {
                        c.fg
                    }))
                    .child(shown),
            )
            .map(|d| {
                if text.is_empty() {
                    d.child(Kbd::new(t, self.keys_of("activity.search@activity")))
                } else {
                    d.child(
                        div()
                            .id("activity-search-clear")
                            .debug_selector(|| "activity-search-clear".into())
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(18.0))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(hsla(c.hover)))
                            .child(Icon::new(path::CLOSE, c.fg3).size(12.0))
                            .on_click(cx.listener(|app, _, _, cx| {
                                cx.stop_propagation();
                                app.activity.typing = false;
                                app.activity.filters.search.clear();
                                app.activity_refilter(cx);
                            })),
                    )
                }
            })
            .into_any_element()
    }

    /// The five cards, each a filter to press.
    fn activity_cards(&self, layout: Layout, cx: &mut Context<Self>) -> Div {
        let gap = if layout.small() { 8.0 } else { 12.0 };
        let mut cards = Outcome::ALL.into_iter().zip(&self.activity.cards);
        let lines = layout.cards().iter().map(|n| {
            div().flex().gap(px(gap)).children(
                cards
                    .by_ref()
                    .take(*n)
                    .map(|(o, tally)| self.activity_card(o, tally, cx))
                    .collect::<Vec<_>>(),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(gap))
            .children(lines.collect::<Vec<_>>())
    }

    fn activity_card(&self, o: Outcome, tally: &Tally, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.theme;
        let color = t.status_color(o.status());
        let on = self.activity.filters.outcome == Some(o);
        let hot = o == Outcome::Needs && tally.n > 0;
        let id = o.status();
        card(t)
            .id(SharedString::from(format!("activity-card-{id}")))
            .debug_selector(move || format!("activity-card-{id}"))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .p(px(14.0))
            .gap(px(6.0))
            .cursor_pointer()
            .map(|d| match (on, hot) {
                (true, _) => d.bg(wash(color, 0.14)).border_color(hsla(color)),
                (_, true) => d.bg(wash(color, 0.08)).border_color(wash(color, 0.34)),
                _ => d,
            })
            .when(!on, |d| d.hover(|s| s.border_color(hsla(t.c.line2))))
            .on_click(cx.listener(move |app, _, _, cx| app.activity_outcome(o, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(11.5))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg2))
                    .child(Icon::new(o.icon(), color).size(14.0))
                    .child(div().min_w_0().truncate().child(o.label())),
            )
            .child(
                div()
                    .text_size(px(28.0))
                    .line_height(px(34.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(if hot { color } else { t.c.fg }))
                    .child(tally.n.to_string()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.0))
                    .text_color(hsla(t.c.fg3))
                    .truncate()
                    .child(tally.note.clone()),
            )
    }

    fn activity_tabs(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let c = &t.c;
        let tabs = KINDS.iter().enumerate().map(|(i, k)| {
            let on = self.activity.filters.kind == i;
            let ink = if on { c.fg } else { c.fg2 };
            div()
                .id(("activity-kind", i))
                .debug_selector(move || format!("activity-kind-{i}"))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .border_1()
                .map(|d| {
                    if on {
                        d.bg(hsla(c.accent_soft)).border_color(hsla(c.accent_ring))
                    } else {
                        d.border_color(gpui::transparent_black())
                            .hover(|s| s.bg(hsla(c.hover)))
                    }
                })
                .cursor_pointer()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(ink))
                .on_click(cx.listener(move |app, _, _, cx| app.activity_kind(i, cx)))
                .child(Icon::new(k.icon, ink).size(14.0))
                .child(k.label)
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .children(tabs)
    }

    /// The filters that are lists, and the way back to everything.
    fn activity_scope(&self, layout: Layout, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let picks = [Pick::Kind, Pick::Project, Pick::Task, Pick::Agent];
        let pills = picks
            .into_iter()
            .filter(|p| *p != Pick::Kind || !layout.tabs())
            .map(|p| self.activity_pill(p, layout.small(), window, cx))
            .collect::<Vec<_>>();
        let clear = self.activity.filters.any().then(|| {
            div()
                .id("activity-clear")
                .debug_selector(|| "activity-clear".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(t.c.hover)))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.accent_fg))
                .on_click(cx.listener(|app, _, _, cx| app.activity_clear(cx)))
                .child("Clear filters")
                .when(!layout.small(), |d| d.child(Kbd::new(t, "esc")))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .children(pills)
            .children(clear)
    }

    fn activity_pill(
        &self,
        pick: Pick,
        small: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = &self.theme;
        let c = &t.c;
        let value = pick.value(&self.activity.filters);
        let on = value.is_some();
        let open = self.activity.menu == Some(pick);
        let label = pick.label();
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id(SharedString::from(format!("activity-pick-{label}")))
                    .debug_selector(move || format!("activity-pick-{label}"))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .pl(px(6.0))
                    .pr(px(8.0))
                    .rounded(px(7.0))
                    .border_1()
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .map(|d| {
                        if on || open {
                            d.bg(hsla(c.accent_soft)).border_color(hsla(c.accent_ring))
                        } else {
                            d.bg(hsla(c.raised))
                                .border_color(hsla(c.line2))
                                .hover(|s| s.bg(hsla(c.hover)))
                        }
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.activity.typing = false;
                        app.activity.menu = Some(pick);
                        cx.notify();
                    }))
                    .when(!small, |d| {
                        d.child(Kbd::new(t, self.keys_of(pick.command())))
                    })
                    .child(div().text_color(hsla(c.fg3)).child(label))
                    .child(
                        div()
                            .max_w(px(180.0))
                            .truncate()
                            .text_color(hsla(if on { c.fg } else { c.fg2 }))
                            .font_weight(FontWeight::MEDIUM)
                            .child(value.map_or_else(|| "All".to_owned(), |(_, l)| l)),
                    )
                    .child(Icon::new(path::DOWN, c.fg3).size(12.0)),
            )
            .when(open, |d| d.child(self.activity_menu(pick, window, cx)))
    }

    /// `pick`'s list, under its button. A press anywhere else only closes it.
    fn activity_menu(&self, pick: Pick, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let c = t.c;
        let n = self.activity_choices(pick).len() + 1;
        #[allow(clippy::cast_precision_loss)]
        let tall = (n as f32 * OPTION_H).min(MENU_H);
        let rows = uniform_list(
            "activity-options",
            n,
            cx.processor(move |app: &mut Self, range: Range<usize>, _, cx| {
                app.activity_options(pick, range, cx)
            }),
        )
        .h(px(tall));
        let menu = div()
            .id("activity-menu")
            .occlude()
            .w(px(if pick == Pick::Task { 380.0 } else { 220.0 }))
            .p(px(5.0))
            .rounded(px(t.radii.panel + 1.0))
            .bg(hsla(c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(t.sizes.ui))
            .child(rows);
        let close = cx.listener(|app: &mut Self, _: &gpui::MouseDownEvent, _, cx| {
            cx.stop_propagation();
            app.activity.menu = None;
            cx.notify();
        });
        let room = window.viewport_size();
        let shade = div()
            .id("activity-menu-shade")
            .occlude()
            .w(room.width)
            .h(room.height)
            .on_any_mouse_down(close);
        div()
            .absolute()
            .top(px(32.0))
            .left_0()
            .child(
                deferred(anchored().position(point(px(0.0), px(0.0))).child(shade))
                    .with_priority(1),
            )
            .child(deferred(anchored().snap_to_window().child(menu)).with_priority(2))
    }

    fn activity_options(
        &self,
        pick: Pick,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let t: &Arc<Theme> = &self.theme;
        let c = t.c;
        let chosen = pick.value(&self.activity.filters).map(|(id, _)| id);
        let choices = self.activity_choices(pick);
        range
            .map(|i| {
                let choice = i.checked_sub(1).and_then(|i| choices.get(i)).cloned();
                let on = choice.as_ref().map(|(c, _)| &c.id) == chosen.as_ref();
                let label = choice
                    .as_ref()
                    .map_or_else(|| "All".to_owned(), |(_, l)| l.clone());
                let to = choice.map(|(c, _)| c);
                div()
                    .id(("activity-option", i))
                    .debug_selector(move || format!("activity-option-{i}"))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .h(px(OPTION_H))
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_color(hsla(c.fg))
                    .hover(move |s| s.bg(hsla(c.accent)).text_color(gpui::white()))
                    .child(
                        div()
                            .flex_none()
                            .w(px(13.0))
                            .when(on, |d| d.child(Icon::new(path::CHECK, c.fg2).size(13.0))),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.activity_set(pick, to.clone(), cx);
                    }))
            })
            .collect()
    }
}
