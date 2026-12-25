//! Draws the Needs you page: the head with its filters, the cards or what was decided, and the
//! selected one's details beside them or, in a narrow window, in their place.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled as _, anchored, deferred, div, px,
};
use jiff::tz::TimeZone;

use super::model::{self, Act};
use super::page::{self, Done, Item, Layout, Press, Section, Tone};
use crate::app::TakoApp;
use crate::components::badge::UrgentTag;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::menu::{Menu, MenuItem};
use crate::components::segmented::Segmented;
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::dashboard::model::age;
use crate::parts::Part;
use crate::prose::prose;
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The width of a card's icon, and of the column it stands in.
const TILE: f32 = 32.0;
/// A tone in the theme's colours.
pub(super) fn color(t: &Theme, tone: Tone) -> Rgba {
    match tone {
        Tone::Good => t.c.green,
        Tone::Waits => t.c.yellow,
        Tone::Bad => t.c.red,
        Tone::Info => t.c.blue,
        Tone::Quiet => t.c.gray,
    }
}

/// The colour of an approval type.
fn ink(t: &Theme, kind: &str) -> Rgba {
    match kind {
        "problem" | "blocker" => t.c.red,
        "merge" => t.c.orange,
        "plan" | "work" => t.c.violet,
        "task" => t.c.blue,
        _ => t.c.yellow,
    }
}

/// What it is, in its colour.
pub(super) fn kind_word(t: &Theme, item: &Item) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(ink(t, item.kind())))
        .child(model::label(item.kind()))
}

pub(super) fn row() -> Div {
    div().flex().flex_row().items_center()
}

pub(super) fn column() -> Div {
    div().flex().flex_col()
}

/// A small heading.
pub(super) fn caption(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(text.into())
}

/// Rows in one or two columns.
fn cells_in(l: Layout, cells: Vec<AnyElement>) -> Div {
    let list = column().gap(px(10.0));
    if !l.two {
        return list.children(cells);
    }
    let mut lines: Vec<Div> = Vec::new();
    let mut cells = cells.into_iter();
    while let Some(first) = cells.next() {
        let cell = || div().flex_1().min_w_0();
        lines.push(
            row()
                .items_start()
                .gap(px(10.0))
                .child(cell().child(first))
                .child(cell().children(cells.next())),
        );
    }
    list.children(lines)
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
pub(super) fn pane(id: &'static str, on: bool) -> gpui::Stateful<Div> {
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
        let head = list
            .is_some()
            .then(|| self.needs_head(&t, l, cx).into_any_element());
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

    /// The title, the count and the filters, the project, and what was decided.
    fn needs_head(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let all = self.needs_waiting();
        let menu = l.phone.then(|| {
            icon_button(t, "needs-menu", path::SIDE_LEFT)
                .debug_selector(|| "needs-menu".into())
                .ml(px(-10.0))
                .on_click(cx.listener(|app, _, _, cx| app.needs_menu(true, cx)))
        });
        let title = row()
            .gap(px(14.0))
            .min_w_0()
            .flex_1()
            .children(menu)
            .child(
                div()
                    .flex_none()
                    .text_size(px(20.0))
                    .line_height(px(28.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Needs you"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(hsla(t.c.fg2))
                    .child(if self.needs.decided {
                        "What you decided".to_owned()
                    } else {
                        page::summary(&all, self.needs_now())
                    }),
            );
        let of = |s: Option<Section>| {
            let n = all
                .iter()
                .filter(|i| s.is_none_or(|s| s == i.section))
                .count();
            (s.map_or("All", Section::label), n)
        };
        let shown: Vec<_> = std::iter::once(None)
            .chain(Section::ALL.map(Some))
            .map(of)
            .collect();
        let at = self
            .needs
            .section
            .and_then(|s| Section::ALL.iter().position(|x| *x == s))
            .map_or(0, |i| i + 1);
        let this = cx.entity().downgrade();
        let filters = Segmented::new(t, "needs-filter", shown.iter().map(|(l, _)| *l), at)
            .counts(shown.iter().map(|(_, n)| *n))
            .none(self.needs.decided)
            .height(l.control())
            .on_select(move |i, _, cx| {
                let _gone = this.update(cx, |app, cx| {
                    app.needs.section = i.checked_sub(1).and_then(|i| Section::ALL.get(i)).copied();
                    app.needs_view_decided(false, cx);
                    app.needs_read(false);
                });
            });
        let decided = self.needs.decided;
        let history = div()
            .id("needs-decided")
            .debug_selector(|| "needs-decided".into())
            .role(gpui::Role::Button)
            .aria_label("Decided")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(l.control().unwrap_or(28.0)))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(if decided { t.c.accent_ring } else { t.c.line2 }))
            .bg(hsla(if decided { t.c.accent_soft } else { t.c.raised }))
            .cursor_pointer()
            .hover(|s| s.bg(hsla(t.c.hover)))
            .tooltip(Tooltip::with_shortcut(
                t,
                if decided {
                    "What waits"
                } else {
                    "What you decided"
                },
                self.key_hint("approval.decided@approval"),
            ))
            .child(
                Icon::new(path::HISTORY, if decided { t.c.accent_fg } else { t.c.fg2 }).size(15.0),
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.needs_view_decided(!app.needs.decided, cx);
            }));
        let own = row()
            .flex_none()
            .gap(px(8.0))
            .child(self.needs_projects(t, l, cx))
            .child(history);
        let head = column()
            .flex_none()
            .gap(px(12.0))
            .pt(px(if l.phone { 12.0 } else { 20.0 }))
            .pb(px(14.0))
            .px(px(l.gutter))
            .border_b_1()
            .border_color(hsla(t.c.line));
        if l.wide {
            return head.child(row().gap(px(10.0)).child(title).child(filters).child(own));
        }
        let first = row().gap(px(12.0)).when(l.phone, |d| d.flex_wrap());
        head.child(first.child(title).child(own)).child(
            div()
                .id("needs-filters")
                .w_full()
                .overflow_x_scroll()
                .child(row().child(filters)),
        )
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
        // What you decided stays where it was: by when it was asked.
        let mut rows: Vec<(i64, AnyElement)> = items
            .iter()
            .enumerate()
            .map(|(n, i)| (i.at, self.needs_card(t, l, i, n == at, cx)))
            .collect();
        rows.extend(
            self.needs
                .done
                .iter()
                .filter(|r| project.is_none_or(|p| p == r.project_id))
                .filter(|r| {
                    let of = Section::of(&r.approval_type);
                    self.needs.section.is_none_or(|on| on == of)
                })
                // Until it leaves the list it is still a card.
                .filter(|r| !self.needs_rows().iter().any(|w| w.id == r.id))
                .map(|r| {
                    let line = page::done(r, &|h| self.needs_name(h), &TimeZone::system());
                    (r.created_at, self.needs_done(t, l, &line, "now"))
                }),
        );
        if !rows.is_empty() {
            rows.sort_by_key(|(at, _)| *at);
            let cells = rows.into_iter().map(|(_, el)| el).collect();
            return list
                .child(cells_in(l, cells).pt(px(16.0)))
                .into_any_element();
        }
        let (title, sub) = if self.needs.section.is_none() && project.is_none() {
            (
                "Nothing needs you",
                "Questions, plans, merges and stuck tasks show here as they come up.",
            )
        } else {
            ("Nothing here", "Nothing waits for you with these filters.")
        };
        list.child(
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
        .into_any_element()
    }

    /// One request: what it asks, its kind and task, its age, and its buttons.
    fn needs_card(
        &self,
        t: &Arc<Theme>,
        l: Layout,
        item: &Item,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let kind = item.kind();
        let col = ink(t, kind);
        let now = self.needs_now();
        let late = now > 0 && item.late(now);
        let id = item.id.clone();
        let about = row()
            .flex_wrap()
            .gap_x(px(9.0))
            .gap_y(px(2.0))
            .mt(px(3.0))
            .text_size(px(12.0))
            .text_color(hsla(c.fg2))
            .child(kind_word(t, item))
            .children(item.task.clone().map(|k| {
                div()
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .child(k)
            }))
            .when(!item.about.is_empty(), |d| {
                d.child(div().min_w_0().child(item.about.clone()))
            })
            .children(item.urgent.then(|| UrgentTag::new(t)));
        let age = (now > 0).then(|| {
            let ink = if late { c.orange } else { c.fg3 };
            row()
                .flex_none()
                .gap(px(5.0))
                .h(px(20.0))
                .text_size(px(12.0))
                .text_color(hsla(ink))
                .child(Icon::new(path::CLOCK, ink).size(12.0))
                .child(age(now, item.at))
        });
        let title = row()
            .items_start()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.title.clone()),
            )
            .children(age);
        // Why a task is stuck is what you decide by; the rest is in the details.
        let why = item
            .row
            .body
            .as_deref()
            .filter(|b| matches!(kind, "problem" | "blocker") && !b.trim().is_empty())
            .map(|b| {
                div().mt(px(8.0)).text_color(hsla(c.fg2)).child(prose(
                    t,
                    page::opening(b),
                    t.sizes.ui,
                ))
            });
        let screen = item.screen.as_ref().map(|s| {
            div()
                .mt(px(8.0))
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
        let buttons = page::presses(item)
            .into_iter()
            .enumerate()
            .map(|(n, b)| {
                // What moves work on is filled in; the rest is only on the selected card.
                let main = n == 0 && (on || matches!(kind, "problem" | "merge"));
                let icon = match (&b.press, kind) {
                    (Press::Decide(Act::Approve), "problem") => Some(path::REFRESH),
                    (Press::Decide(Act::Approve), "merge") => Some(path::CHECK),
                    _ => None,
                };
                let look = match &b.press {
                    _ if b.danger => ButtonKind::Danger,
                    Press::Option(_) => ButtonKind::Secondary,
                    _ if main => ButtonKind::Primary,
                    _ => ButtonKind::Secondary,
                };
                let (key, id) = (SharedString::from(format!("{id}-{n}")), id.clone());
                Button::new(t, key, b.label)
                    .kind(look)
                    .when_some(icon, Button::icon)
                    .shortcut(self.keys_of(&b.command))
                    .height(Some(l.control().unwrap_or(28.0)))
                    .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                        // The card under the button is not clicked with it, and the second
                        // click of two may already be over the next card's button.
                        cx.stop_propagation();
                        if e.click_count() <= 1 {
                            app.needs_press(&id, &b.press, cx);
                        }
                    }))
            })
            .collect::<Vec<_>>();
        let tile = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(TILE))
            .rounded(px(8.0))
            .bg(wash(col, 0.15))
            .child(Icon::new(super::type_icon(kind), col).size(17.0));
        let selector = format!("need-{}", item.id);
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .flex()
            .flex_row()
            .gap(px(14.0))
            .p(px(14.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(if on { c.accent_ring } else { c.line }))
            .bg(hsla(if on { c.accent_soft } else { c.raised }))
            .when(!on, |d| d.hover(|s| s.border_color(hsla(c.line2))))
            .cursor_pointer()
            .when(!l.phone, |d| d.child(tile))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .child(about)
                    .children(why)
                    .children(screen)
                    .child(
                        row()
                            .flex_wrap()
                            .gap(px(8.0))
                            .mt(px(11.0))
                            .children(buttons),
                    ),
            )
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
            let head = caption(t, day).pt(px(16.0)).pb(px(8.0));
            column().child(head).child(cells_in(l, cells))
        }))
        .into_any_element()
    }
}
