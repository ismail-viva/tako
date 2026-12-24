//! Draws the Needs you page: the head with its filters, the cards in their sections or what was
//! decided, and the selected one's details beside them or, in a narrow window, in their place.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled as _, anchored, deferred, div, px,
};
use jiff::tz::TimeZone;
use tako_proto::approval::ApprovalRow;
use tako_proto::setup::SummaryTask;

use super::model::{self, Act};
use super::page::{self, Done, Item, Layout, Press, Section, Tone};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge, UrgentTag, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path, type_glyph};
use crate::components::menu::{Menu, MenuItem};
use crate::components::segmented::Segmented;
use crate::components::{hsla, wash};
use crate::dashboard::model::age;
use crate::parts::Part;
use crate::prose::{mono, prose};
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::tasks::card::{progress_bar, ws_chip};
use crate::tasks::model::stage_words;
use crate::theme::Theme;

/// The width of a card's icon, and of the column it stands in.
const TILE: f32 = 34.0;
/// Under this height the filters are lower.
const LOW: f32 = 700.0;

/// A tone in the theme's colours.
fn color(t: &Theme, tone: Tone) -> Rgba {
    match tone {
        Tone::Good => t.c.green,
        Tone::Waits => t.c.yellow,
        Tone::Bad => t.c.red,
        Tone::Quiet => t.c.gray,
    }
}

/// The colour of what waits: blocked is red, pending yellow.
fn waits(t: &Theme, blocked: bool) -> Rgba {
    color(t, if blocked { Tone::Bad } else { Tone::Waits })
}

/// The status of what waits, with its icon.
fn pill(t: &Arc<Theme>, item: &Item) -> StatusBadge {
    let (label, glyph) = if item.blocked {
        ("Blocked", path::RISK)
    } else {
        ("Pending", path::CLOCK)
    };
    StatusBadge::new(t, "needs")
        .label(label)
        .mark(glyph, waits(t, item.blocked))
}

fn row() -> Div {
    div().flex().flex_row().items_center()
}

fn column() -> Div {
    div().flex().flex_col()
}

/// A small heading in the details.
fn caption(t: &Theme, text: &'static str) -> Div {
    div()
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(text)
}

/// A button that is only an icon.
fn icon_button(t: &Theme, id: &'static str, glyph: Glyph) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(44.0))
        .rounded(px(t.radii.control))
        .cursor_pointer()
        .hover(|s| s.bg(hsla(t.c.hover)))
        .child(Icon::new(glyph, t.c.fg2).size(18.0))
}

/// Scrolls up and down when `on`; else it is as tall as what is in it.
fn pane(id: &'static str, on: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .min_w_0()
        .when(on, |d| d.flex_1().min_h_0().overflow_y_scroll())
}

impl TakoApp {
    /// Now, for ages: takod's clock.
    fn needs_now(&self) -> i64 {
        self.store.summary.as_ref().map_or(0, |s| s.now)
    }

    /// How the page is laid out in the window as it is.
    pub(super) fn needs_layout(&self) -> Layout {
        let side = if self.sidebar_over() {
            0.0
        } else {
            self.sidebar_width()
        };
        Layout::of(self.width, self.height, side)
    }

    /// The screen.
    pub(crate) fn needs_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        if self.store.approvals.is_none() {
            return StateView::loading(&t, "Reading what needs you…").into_any_element();
        }
        let l = self.needs_layout();
        let items = self.needs_items();
        let at = self.needs_at(&items);
        let selected = items.get(at);
        let details = selected.filter(|_| !l.one || self.needs.detail);
        let list = (!l.one || details.is_none()).then(|| {
            column()
                .flex_1()
                .min_w_0()
                .when(!l.short, |d| d.min_h_0().h_full())
                .child(self.needs_list(&t, l, &items, at, cx))
        });
        let details = details.map(|item| {
            let aside = column()
                .bg(t.glass.pane(t.c.win))
                .when(!l.short, |d| d.min_h_0().h_full())
                .when(l.one, |d| d.flex_1().min_w_0())
                .when(!l.one, |d| {
                    d.flex_none()
                        .w(px(l.panel))
                        .border_l_1()
                        .border_color(hsla(t.c.line))
                })
                .child(self.needs_details(&t, l, item, cx));
            self.part(Part::Detail, aside)
        });
        let back = (l.one && details.is_some()).then(|| self.needs_bar(&t, at, items.len(), cx));
        let head = list.is_some().then(|| {
            self.needs_head(&t, l, self.height < LOW, cx)
                .into_any_element()
        });
        let scroll = if details.is_some() {
            &self.parts.scroll
        } else {
            self.needs.reveal.handle()
        };
        let body = div()
            .flex()
            .flex_row()
            .w_full()
            .when(!l.short, |d| d.flex_1().min_h_0())
            .children(list.map(|d| self.part(Part::List, d)))
            .children(details);
        div()
            .id("needs-page")
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .when(l.short, |d| d.overflow_y_scroll().track_scroll(scroll))
            .children(back)
            .children(head)
            .child(body)
            .into_any_element()
    }

    /// The bar over the details where they take the list's place.
    fn needs_bar(
        &self,
        t: &Arc<Theme>,
        at: usize,
        of: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        row()
            .flex_none()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(2.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .id("needs-back")
                    .debug_selector(|| "needs-back".into())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(44.0))
                    .pl(px(6.0))
                    .pr(px(10.0))
                    .rounded(px(t.radii.control))
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(t.c.hover)))
                    .text_color(hsla(t.c.accent_fg))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Icon::new(path::BACK, t.c.accent_fg).size(18.0))
                    .child("Needs you".into_any_element())
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.needs.detail = false;
                        app.needs.typing = false;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg2))
                    .child(format!("{} of {of}", at + 1)),
            )
            .child(
                icon_button(t, "needs-previous", path::UP)
                    .on_click(cx.listener(|app, _, _, cx| app.needs_move(-1, cx))),
            )
            .child(
                icon_button(t, "needs-next", path::DOWN)
                    .on_click(cx.listener(|app, _, _, cx| app.needs_move(1, cx))),
            )
    }

    /// The title, the counts, the project, Waiting or Decided, and the filters.
    fn needs_head(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        low: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let all = self.needs_waiting();
        let menu = l.phone.then(|| {
            icon_button(t, "needs-menu", path::SIDE_LEFT)
                .debug_selector(|| "needs-menu".into())
                .ml(px(-10.0))
                .on_click(cx.listener(|app, _, _, cx| app.needs_menu(true, cx)))
        });
        let this = cx.entity().downgrade();
        let view = Segmented::new(
            t,
            "needs-view",
            ["Waiting", "Decided"],
            usize::from(self.needs.decided),
        )
        .height(l.control())
        .on_select(move |i, _, cx| {
            let _gone = this.update(cx, |app, cx| app.needs_view_decided(i == 1, cx));
        });
        let title = row()
            .gap(px(12.0))
            .min_w_0()
            .children(menu)
            .child(
                div()
                    .flex_none()
                    .text_size(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Needs you"),
            )
            .child(
                div()
                    .min_w_0()
                    .text_size(px(12.5))
                    .text_color(hsla(t.c.fg2))
                    .child(page::summary(&all)),
            );
        let controls = row()
            .flex_none()
            .gap(px(12.0))
            .when(l.phone, |d| d.w_full().justify_between())
            .child(self.needs_projects(t, l, cx))
            .child(view);
        let chips = std::iter::once(None)
            .chain(Section::ALL.map(Some))
            .map(|s| {
                let n = all
                    .iter()
                    .filter(|i| s.is_none_or(|s| s == i.section))
                    .count();
                self.needs_chip(t, l, s, n, low, cx)
            })
            .collect::<Vec<_>>();
        column()
            .flex_none()
            .gap(px(14.0))
            .pt(px(if l.phone { 12.0 } else { 18.0 }))
            .pb(px(14.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(l.gutter))
                    .child(title)
                    .child(controls),
            )
            .child(
                row()
                    .id("needs-filters")
                    .w_full()
                    .gap(px(if l.one { 6.0 } else { 10.0 }))
                    .px(px(l.gutter))
                    .when(!l.spread, |d| d.overflow_x_scroll())
                    .children(chips),
            )
    }

    /// A filter with how many it has; none is all of them.
    fn needs_chip(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        section: Option<Section>,
        n: usize,
        low: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let on = !self.needs.decided && self.needs.section == section;
        let (label, glyph) = section.map_or(("All", path::INBOX), |s| (s.label(), s.icon()));
        let ink = match section {
            _ if n == 0 => t.c.fg3,
            None => t.c.fg2,
            Some(s) => waits(t, matches!(s, Section::Blockers | Section::Stuck)),
        };
        let selector = format!("needs-filter-{label}");
        div()
            .id(label)
            .debug_selector(move || selector)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .when(l.spread, |d| d.flex_1())
            .gap(px(if l.one { 5.0 } else { 8.0 }))
            .h(px(if low && !l.phone { 36.0 } else { 44.0 }))
            .px(px(if l.one { 9.0 } else { 12.0 }))
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(if on { t.c.accent_ring } else { t.c.line }))
            .bg(hsla(if on { t.c.accent_soft } else { t.c.raised }))
            .cursor_pointer()
            .when(!on, |d| d.hover(|s| s.bg(hsla(t.c.hover))))
            .child(Icon::new(glyph, ink).size(16.0))
            .child(
                div()
                    .flex_1()
                    .whitespace_nowrap()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(t.c.fg2))
                    .child(label.into_any_element()),
            )
            .child(
                div()
                    .text_size(px(if l.one { 14.0 } else { 17.0 }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(n.to_string().into_any_element()),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.needs.section = section;
                app.needs_view_decided(false, cx);
            }))
    }

    /// The project filter and its menu.
    fn needs_projects(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let on = self.needs.project.as_deref();
        let label = self
            .store
            .projects
            .iter()
            .find(|p| Some(p.id.as_str()) == on)
            .map_or_else(|| "All projects".to_owned(), |p| p.name.clone());
        let chip = div()
            .id("needs-project")
            .debug_selector(|| "needs-project".into())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(l.control().unwrap_or(28.0)))
            .px(px(10.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(t.c.line2))
            .bg(hsla(if on.is_some() {
                t.c.accent_soft
            } else {
                t.c.raised
            }))
            .cursor_pointer()
            .hover(|s| s.bg(hsla(t.c.hover)))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .child(Icon::new(path::PROJECTS, t.c.fg3).size(13.0))
            .child(
                div()
                    .max_w(px(160.0))
                    .truncate()
                    .child(label.into_any_element()),
            )
            .child(Icon::new(path::DOWN, t.c.fg3).size(12.0))
            .on_click(cx.listener(|app, _, _, cx| {
                app.needs.projects_open = !app.needs.projects_open;
                cx.notify();
            }));
        let menu = self.needs.projects_open.then(|| {
            let ids: Vec<Option<String>> = std::iter::once(None)
                .chain(self.store.projects.iter().map(|p| Some(p.id.clone())))
                .collect();
            let items = std::iter::once(MenuItem::action("All projects"))
                .chain(
                    self.store
                        .projects
                        .iter()
                        .map(|p| MenuItem::with_shortcut(p.name.clone(), p.key.clone())),
                )
                .collect();
            let this = cx.entity().downgrade();
            let menu = Menu::new(t, items).on_pick(move |i, _, cx| {
                let _gone = this.update(cx, |app, cx| {
                    app.needs.project = ids.get(i).cloned().flatten();
                    app.needs.projects_open = false;
                    app.needs.detail = false;
                    app.needs.reveal.top();
                    cx.notify();
                });
            });
            div()
                .absolute()
                .top(px(l.control().unwrap_or(28.0) + 4.0))
                .left_0()
                .child(
                    deferred(
                        anchored().snap_to_window().child(
                            div()
                                .id("needs-project-menu")
                                .occlude()
                                .max_h(px(360.0))
                                .overflow_y_scroll()
                                .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                    app.needs.projects_open = false;
                                    cx.notify();
                                }))
                                .child(menu),
                        ),
                    )
                    .with_priority(1),
                )
        });
        div().relative().flex_none().child(chip).children(menu)
    }

    /// The cards in their sections, or what was decided.
    fn needs_list(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        items: &[Item],
        at: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = pane("needs-list", !l.short)
            .px(px(l.gutter))
            .pt(px(4.0))
            .pb(px(24.0))
            .when(!l.short, |d| d.track_scroll(self.needs.reveal.handle()));
        if self.needs.decided {
            return self.needs_decided(t, l, list);
        }
        let project = self.needs.project.as_deref();
        let done: Vec<&ApprovalRow> = self
            .needs
            .done
            .iter()
            .filter(|r| project.is_none_or(|p| p == r.project_id))
            // Until it leaves the list it is still a card.
            .filter(|r| !self.needs_rows().iter().any(|w| w.id == r.id))
            .collect();
        let sections = Section::ALL.into_iter().filter_map(|s| {
            if self.needs.section.is_some_and(|on| on != s) {
                return None;
            }
            // What you decided stays where it was: by when it was asked.
            let mut rows: Vec<((bool, i64), AnyElement)> = items
                .iter()
                .enumerate()
                .filter(|(_, i)| i.section == s)
                .map(|(n, i)| ((!i.urgent, i.at), self.needs_card(t, l, i, n == at, cx)))
                .collect();
            rows.extend(
                done.iter()
                    .filter(|r| Section::of(&r.approval_type) == s)
                    .map(|r| {
                        let line = page::done(r, &|h| self.needs_name(h), &TimeZone::system());
                        ((true, r.created_at), self.needs_done(t, l, &line, "now"))
                    }),
            );
            if rows.is_empty() {
                return None;
            }
            rows.sort_by_key(|(order, _)| *order);
            let sub = (s == Section::Stuck).then_some("No agent asked, but the task can't go on");
            let cells = rows.into_iter().map(|(_, el)| el).collect();
            Some(self.needs_section(t, l, s.label(), sub, cells))
        });
        let sections: Vec<_> = sections.collect();
        if sections.is_empty() {
            let (title, sub) = if self.needs.section.is_none() && project.is_none() {
                (
                    "Nothing needs you",
                    "Questions, permissions, approvals and blockers show here.",
                )
            } else {
                ("Nothing here", "Nothing waits for you with these filters.")
            };
            return list
                .child(
                    column()
                        .items_center()
                        .gap(px(4.0))
                        .py(px(88.0))
                        .text_center()
                        .child(Icon::new(path::CHECK, t.c.green).size(30.0))
                        .child(
                            div()
                                .mt(px(8.0))
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(div().text_color(hsla(t.c.fg2)).child(sub)),
                )
                .into_any_element();
        }
        list.children(sections).into_any_element()
    }

    /// A heading over its rows, in one or two columns.
    #[allow(clippy::unused_self)]
    fn needs_section(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        label: impl Into<SharedString>,
        sub: Option<&'static str>,
        cells: Vec<AnyElement>,
    ) -> Div {
        let mut lines: Vec<Div> = Vec::new();
        if l.two {
            let mut cells = cells.into_iter();
            while let Some(first) = cells.next() {
                let cell = || div().flex_1().min_w_0();
                lines.push(
                    row()
                        .items_start()
                        .gap(px(8.0))
                        .child(cell().child(first))
                        .child(cell().children(cells.next())),
                );
            }
        } else {
            lines.extend(cells.into_iter().map(|c| div().child(c)));
        }
        column()
            .gap(px(8.0))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .pt(px(16.0))
                    .text_size(px(12.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg2))
                            .child(label.into()),
                    )
                    .children(sub.map(|s| div().text_color(hsla(t.c.fg3)).child(s))),
            )
            .children(lines)
    }

    /// One request or stuck task: what it is in a line, who asks about which task, its status
    /// and age, and its buttons.
    fn needs_card(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let col = waits(t, item.blocked);
        let now = self.needs_now();
        let late = now > 0 && item.late(now);
        let id = item.id.clone();
        let about = row()
            .gap(px(7.0))
            .min_w_0()
            .overflow_hidden()
            .text_size(px(12.0))
            .text_color(hsla(c.fg2))
            .children(item.who.as_deref().map(|w| self.agent_avatar(w, 18.0)))
            .child(div().flex_none().child(match (&item.who, &item.row) {
                (Some(who), _) => who.clone(),
                (None, Some(_)) => "Tako".to_owned(),
                (None, None) => "No agent".to_owned(),
            }))
            .children(item.task.clone().map(|k| {
                div()
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_size(px(11.5))
                    .child(k)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(c.fg3))
                    .child(item.task_title.clone()),
            );
        let meta = row()
            .flex_none()
            .gap(px(8.0))
            .h(px(20.0))
            .children(item.urgent.then(|| UrgentTag::new(t)))
            .child(pill(t, item))
            .children((now > 0).then(|| {
                let ink = if late { c.orange } else { c.fg2 };
                row()
                    .gap(px(4.0))
                    .when(!l.tight, |d| d.min_w(px(44.0)).justify_end())
                    .text_size(px(12.0))
                    .text_color(hsla(ink))
                    .when(late, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(Icon::new(path::CLOCK, ink).size(12.0))
                    .child(age(now, item.at))
            }));
        let title = div()
            .text_size(px(14.0))
            .line_height(px(20.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(c.fg))
            .child(item.title.clone());
        let words = column()
            .flex_1()
            .min_w_0()
            .gap(px(4.0))
            .child(title)
            .child(about);
        let words = if l.tight {
            words.child(meta)
        } else {
            row()
                .items_start()
                .flex_1()
                .min_w_0()
                .gap(px(12.0))
                .child(words)
                .child(meta)
        };
        let screen = item.screen.as_ref().map(|s| {
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(hsla(c.line))
                .bg(hsla(c.term))
                .font(t.fonts.mono.clone())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .child(s.clone())
        });
        // The first button is filled on the selected card only: one main action at a time.
        let buttons = page::presses(item)
            .into_iter()
            .enumerate()
            .map(|(n, (label, press))| {
                let kind = match &press {
                    Press::Decide(Act::Reject) => ButtonKind::Danger,
                    Press::Option(_) => ButtonKind::Secondary,
                    _ if n == 0 && on => ButtonKind::Primary,
                    _ => ButtonKind::Secondary,
                };
                let (key, id) = (SharedString::from(format!("{id}-{n}")), id.clone());
                Button::new(t, key, label)
                    .kind(kind)
                    .height(Some(l.control().unwrap_or(28.0)))
                    .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                        // The card under the button is not clicked with it, and the second
                        // click of two may already be over the next card's button.
                        cx.stop_propagation();
                        if e.click_count() <= 1 {
                            app.needs_press(&id, &press, cx);
                        }
                    }))
            })
            .collect::<Vec<_>>();
        let below = px(if l.phone { 0.0 } else { TILE + 12.0 });
        let selector = format!("need-{}", item.id);
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(if on { c.accent_ring } else { c.line }))
            .bg(hsla(if on { c.accent_soft } else { c.raised }))
            .when(!on, |d| d.hover(|s| s.border_color(hsla(c.line2))))
            .cursor_pointer()
            .child(
                row()
                    .items_start()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(TILE))
                            .rounded(px(8.0))
                            .bg(wash(col, 0.15))
                            .child(Icon::new(item.section.icon(), col).size(18.0)),
                    )
                    .child(words),
            )
            .children(screen.map(|s| div().pl(below).child(s)))
            .child(row().flex_wrap().gap(px(8.0)).pl(below).children(buttons))
            .children(self.needs.reveal.mark(on))
            .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                app.needs_select(Some(id.clone()), cx);
                app.needs.detail = true;
                if e.click_count() > 1 {
                    app.needs_open_task(cx);
                }
            }))
            .into_any_element()
    }

    /// A decided request in one line.
    #[allow(clippy::unused_self)]
    fn needs_done(&self, t: &Arc<Theme>, l: Layout, done: &Done, when: &str) -> AnyElement {
        let (did, tone, glyph) = page::outcome(&done.row);
        let col = color(t, tone);
        let head = row()
            .gap(px(12.0))
            .when(l.tight, |d| d.w_full())
            .when(!l.tight, |d| d.flex_1().min_w_0())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(TILE))
                    .child(Icon::new(glyph, col).size(17.0)),
            )
            .child(
                div()
                    .flex_none()
                    .when(l.tight, |d| d.flex_1())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(col))
                    .child(did),
            )
            .when(!l.tight, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(t.c.fg2))
                        .child(done.title.clone()),
                )
            })
            .children(done.row.task.clone().map(|k| {
                self.link(format!("done-{}", done.row.id), Ref::Task(k.clone()))
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_size(px(11.5))
                    .text_color(hsla(t.c.fg2))
                    .child(k)
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg3))
                    .child(when.to_owned()),
            );
        column()
            .justify_center()
            .gap(px(2.0))
            .min_h(px(42.0))
            .px(px(14.0))
            .py(px(6.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(t.c.line))
            .text_size(px(12.5))
            .child(head)
            .when(l.tight, |d| {
                d.child(
                    div()
                        .pl(px(TILE + 12.0))
                        .text_color(hsla(t.c.fg2))
                        .child(done.title.clone()),
                )
            })
            .into_any_element()
    }

    /// Everything decided, newest first, by day.
    fn needs_decided(&self, t: &Arc<Theme>, l: Layout, list: gpui::Stateful<Div>) -> AnyElement {
        let rows = match &self.needs.all {
            None => return StateView::loading(t, "Reading what you decided…").into_any_element(),
            Some(Err(e)) => {
                return StateView::error(t, "Can't read what you decided", e.clone())
                    .into_any_element();
            }
            Some(Ok(rows)) => rows,
        };
        let days = page::decided(
            rows,
            self.needs.project.as_deref(),
            self.needs_now(),
            &|h| self.needs_name(h),
            &TimeZone::system(),
        );
        if days.is_empty() {
            return StateView::empty(
                t,
                "Nothing decided yet",
                "What you approve, answer, allow or reject shows here.",
            )
            .into_any_element();
        }
        list.children(days.into_iter().map(|(day, lines)| {
            let cells = lines
                .iter()
                .map(|d| self.needs_done(t, l, d, &d.when))
                .collect();
            self.needs_section(t, l, day, None, cells)
        }))
        .into_any_element()
    }

    /// The selected one in full, over its note and buttons.
    fn needs_details(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let task = item
            .task
            .as_deref()
            .and_then(|k| self.store.board.as_ref()?.tasks.iter().find(|t| t.key == k));
        let now = self.needs_now();
        let asked = (now > 0).then(|| match (&item.row, age(now, item.at)) {
            (Some(_), a) if a == "now" => "Asked just now".to_owned(),
            (Some(_), a) => format!("Asked {a} ago"),
            (None, a) if a == "now" => "Changed just now".to_owned(),
            (None, a) => format!("{a} without a change"),
        });
        let head = row()
            .flex_wrap()
            .gap(px(8.0))
            .child(Icon::new(item.section.icon(), waits(t, item.blocked)).size(17.0))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(item.kind()))
            .child(pill(t, item))
            .children(item.urgent.then(|| UrgentTag::new(t)))
            .child(div().flex_1())
            .children(asked.map(|a| div().text_size(px(12.0)).text_color(hsla(t.c.fg3)).child(a)));
        let session = item.row.as_ref().and_then(|r| r.session.clone());
        let who = match (&item.row, &item.who, &session) {
            (None, Some(w), _) => format!("{w} is assigned"),
            (None, None, _) => "No agent is assigned".to_owned(),
            (_, Some(w), Some(s)) => format!("{w} asks from {s}"),
            (_, Some(w), None) => format!("{w} asks"),
            (_, None, _) => "Asked by Tako".to_owned(),
        };
        let who = match item.who.as_ref().and(session.clone()) {
            Some(who_id) => self
                .link(
                    "need-detail-session",
                    Ref::Agent {
                        who: who_id,
                        task: None,
                    },
                )
                .child(who),
            None => div().id("need-detail-session").child(who),
        };
        let from = row()
            .gap(px(8.0))
            .text_size(px(12.5))
            .text_color(hsla(t.c.fg2))
            .children(item.who.as_deref().map(|w| self.agent_avatar(w, 24.0)))
            .child(div().flex_1().min_w_0().child(who.min_w_0()))
            .children(session.map(|_| {
                Button::new(t, "needs-session", "Open session")
                    .kind(ButtonKind::Secondary)
                    .icon(path::SESSIONS)
                    .height(l.control())
                    .on_click(cx.listener(|app, _, _, cx| app.needs_open_session(cx)))
            }));
        let body = pane("needs-detail", !l.short)
            .when(!l.short, |d| d.track_scroll(&self.parts.scroll))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .px(px(l.gutter))
            .py(px(20.0))
            .child(head)
            .child(
                div()
                    .text_size(px(19.0))
                    .line_height(px(26.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.title.clone()),
            )
            .child(from)
            .children(self.needs_text(t, item, task))
            .children(
                item.row
                    .as_ref()
                    .filter(|r| !r.options.is_empty())
                    .map(|r| self.needs_options(t, item, r, cx)),
            )
            .children(
                item.task
                    .as_ref()
                    .map(|k| self.needs_task(t, l, k, task, cx)),
            );
        column()
            .w_full()
            .when(!l.short, |d| d.flex_1().min_h_0())
            .child(body)
            .child(self.needs_foot(t, l, item, cx))
    }

    /// What was written with the request.
    #[allow(clippy::unused_self)]
    fn needs_text(
        &self,
        t: &Arc<Theme>,
        item: &Item,
        task: Option<&SummaryTask>,
    ) -> Option<AnyElement> {
        let boxed = |d: Div| {
            d.px(px(14.0))
                .py(px(12.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(hsla(t.c.line))
        };
        let Some(row) = &item.row else {
            let text = if task.is_some_and(|t| t.needs_answer) {
                "Its questions were never answered. Answer them in Inbox, and it can go on."
            } else {
                "No agent asked about this one. Open the task to see why it stopped, then retry \
                 or resume it."
            };
            return Some(
                boxed(div())
                    .bg(hsla(t.c.raised))
                    .child(text)
                    .into_any_element(),
            );
        };
        let text = row.body.as_deref().filter(|b| !b.trim().is_empty())?;
        Some(if item.section == Section::Permissions {
            column()
                .gap(px(6.0))
                .child(caption(t, "What the terminal shows"))
                .child(boxed(mono(t, text)))
                .into_any_element()
        } else {
            boxed(prose(t, text, t.sizes.ui))
                .bg(hsla(t.c.raised))
                .into_any_element()
        })
    }

    /// A question's suggested answers: a pick goes in the note.
    fn needs_options(
        &self,
        t: &Arc<Theme>,
        item: &Item,
        r: &ApprovalRow,
        cx: &mut Context<Self>,
    ) -> Div {
        let note = self.needs_note(&item.id);
        let options = r.options.iter().enumerate().map(|(i, o)| {
            let n = i + 1;
            let picked = note == o;
            div()
                .id(SharedString::from(format!("need-option-{n}")))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_h(px(40.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(hsla(if picked { t.c.accent_soft } else { t.c.raised }))
                .border_1()
                .border_color(hsla(if picked { t.c.accent_ring } else { t.c.line2 }))
                .when(!picked, |e| e.hover(|s| s.bg(hsla(t.c.hover))))
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                .child(Kbd::new(t, n.to_string()))
                .child(div().flex_1().min_w_0().child(o.clone()))
                .on_click(cx.listener(move |app, _, _, cx| app.needs_pick(n, cx)))
        });
        column()
            .gap(px(8.0))
            .child(caption(t, "Suggested answers"))
            .children(options)
    }

    /// The task it is about: priority, status and how far each workspace is.
    fn needs_task(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        key: &str,
        task: Option<&SummaryTask>,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let line = || row().gap(px(10.0)).min_h(px(26.0));
        let fact = |k: &'static str, v: String, ink: Rgba| {
            line()
                .child(
                    div()
                        .w(px(84.0))
                        .flex_none()
                        .text_color(hsla(c.fg3))
                        .child(k),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(ink))
                        .child(v),
                )
        };
        let glyph = task
            .and_then(|t| t.task_type.as_ref())
            .map_or(path::TASKS, |ty| type_glyph(&ty.icon));
        let head = row()
            .gap(px(8.0))
            .mb(px(8.0))
            .child(Icon::new(glyph, c.fg2).size(15.0))
            .child(
                self.link("need-detail-task", Ref::Task(key.to_owned()))
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(key.to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(task.map(|t| t.title.clone())),
            )
            // A stuck task has this as its main button.
            .children((!self.needs_is_stuck(key)).then(|| {
                Button::new(t, "needs-task", "Open task")
                    .kind(ButtonKind::Secondary)
                    .height(l.control())
                    .when_some(self.key_hint("task.open@approval"), Button::shortcut)
                    .on_click(cx.listener(|app, _, _, cx| app.needs_open_task(cx)))
            }));
        let mut out = column()
            .pt(px(14.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .text_size(px(12.5))
            .child(head);
        let Some(task) = task else {
            return out;
        };
        let priority = u8::try_from(task.priority).unwrap_or(4).min(4);
        let urgent = if priority == 0 { " · Urgent" } else { "" };
        let status = t.status_color(&task.lifecycle);
        out = out
            .child(fact(
                "Priority",
                format!("P{priority}{urgent}"),
                t.priority_color(priority),
            ))
            .child(fact("Status", status_label(&task.lifecycle), status));
        out.children(task.tracks.iter().map(|k| {
            let stage = match k.stage.as_str() {
                "" => status_label(&k.status),
                stage => stage_words(stage),
            };
            let percent = k.progress.min(100);
            let bar = match k.status.as_str() {
                "waiting" => c.yellow,
                "succeeded" => c.green,
                other => t.status_color(other),
            };
            let ws = self.ws_color_of(&k.workspace).unwrap_or(c.violet);
            line()
                .child(
                    row()
                        .w(px(84.0))
                        .flex_none()
                        .child(ws_chip(t, &k.workspace, ws)),
                )
                .child(div().w(px(104.0)).flex_none().truncate().child(stage))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(progress_bar(t, percent, bar).h(px(5.0))),
                )
                .child(
                    row()
                        .w(px(36.0))
                        .flex_none()
                        .justify_end()
                        .text_color(hsla(c.fg2))
                        .child(format!("{percent}%")),
                )
        }))
    }

    fn needs_is_stuck(&self, key: &str) -> bool {
        self.needs_selected()
            .is_some_and(|(_, i)| i.row.is_none() && i.task.as_deref() == Some(key))
    }

    /// The note, why the last decision wasn't sent, what the decision does, and the buttons.
    fn needs_foot(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let foot = column()
            .flex_none()
            .gap(px(10.0))
            .px(px(l.gutter))
            .pt(px(14.0))
            .pb(px(16.0))
            .border_t_1()
            .border_color(hsla(t.c.line));
        let buttons = || row().flex_wrap().justify_end().gap(px(8.0));
        let height = Some(l.control().unwrap_or(28.0));
        let button = |id: &'static str, label: &'static str, kind, key: &str| {
            Button::new(t, id, label)
                .kind(kind)
                .height(height)
                .grow(l.phone)
                .when_some(self.key_hint(key), Button::shortcut)
        };
        let Some(r) = &item.row else {
            let open = button(
                "needs-task",
                "Open task",
                ButtonKind::Primary,
                "task.open@approval",
            );
            return foot.child(
                buttons()
                    .child(open.on_click(cx.listener(|app, _, _, cx| app.needs_open_task(cx)))),
            );
        };
        let b = model::buttons(&r.approval_type);
        let next = page::next(r, item.who.as_deref().unwrap_or("the agent"));
        foot.child(self.needs_note_box(t, item, b.note_hint, cx))
            .children(self.needs_warn(&item.id).map(|w| {
                row()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(t.c.red))
                    .child(Icon::new(path::ALERT, t.c.red).size(14.0))
                    .child(div().flex_1().min_w_0().child(w.to_owned()))
            }))
            .when(!next.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(hsla(t.c.fg2))
                        .child(next),
                )
            })
            .child(
                buttons()
                    .children(b.reject.map(|label| {
                        button(
                            "needs-reject",
                            label,
                            ButtonKind::Danger,
                            "approval.deny@approval",
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.needs_decide(Act::Reject, cx)))
                    }))
                    .children(b.secondary.map(|label| {
                        button(
                            "needs-changes",
                            label,
                            ButtonKind::Secondary,
                            "approval.request_changes@approval",
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.needs_decide(Act::Changes, cx)))
                    }))
                    .child(
                        button(
                            "needs-approve",
                            b.primary,
                            ButtonKind::Primary,
                            "approval.approve@approval",
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.needs_decide(Act::Approve, cx))),
                    ),
            )
    }

    /// The note: a click types in it.
    fn needs_note_box(
        &self,
        t: &Arc<Theme>,
        item: &Item,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typing = self.needs.typing && self.needs.selected.as_ref() == Some(&item.id);
        let note = self.needs_note(&item.id);
        let inside = if typing && !note.is_empty() {
            let edit = crate::new_task::Editing::of(
                self.needs.caret,
                Some(cx.entity().downgrade()),
                |app, at, extend| {
                    let needs = &mut app.needs;
                    needs.caret.place(&needs.note, at, extend);
                },
            );
            crate::new_task::edited_text(t, note, edit)
        } else if note.is_empty() {
            let caret = div().w(px(1.5)).h(px(15.0)).bg(hsla(t.c.accent_fg));
            row()
                .when(typing, |d| d.child(caret))
                .child(hint.into_any_element())
                .into_any_element()
        } else {
            SharedString::from(note.to_owned()).into_any_element()
        };
        div()
            .id("needs-note")
            .debug_selector(|| "needs-note".into())
            .w_full()
            .min_h(px(56.0))
            .max_h(px(160.0))
            .overflow_y_scroll()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(7.0))
            .bg(hsla(t.c.content))
            .border_1()
            .border_color(hsla(if self.needs_warn(&item.id).is_some() {
                t.c.red
            } else if typing {
                t.c.accent
            } else {
                t.c.line2
            }))
            .text_color(hsla(if note.is_empty() { t.c.fg3 } else { t.c.fg }))
            .child(inside)
            .on_click(cx.listener(|app, _, _, cx| {
                // A click in the note being typed places the caret; it doesn't move it back.
                if !app.needs.typing {
                    app.needs_start_note(cx);
                }
            }))
    }
}
