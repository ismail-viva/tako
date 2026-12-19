//! The hidden gallery window (`tako-app --gallery`): every component of the kit, in every
//! built-in theme, for comparing with the design.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    TitlebarOptions, Window, WindowOptions, div, px,
};

use crate::components::avatar::{self, Avatar};
use crate::components::badge::{CountBadge, Kbd, PriorityBadge, StatusBadge};
use crate::components::button::{Button, ButtonKind};
use crate::components::card::Card;
use crate::components::confirm::ConfirmDialog;
use crate::components::feedback::{Banner, StateView};
use crate::components::hsla;
use crate::components::input::{InputKind, TextInput};
use crate::components::list_row::ListRow;
use crate::components::menu::{Menu, MenuItem};
use crate::components::origin::{Origin, OriginChip};
use crate::components::segmented::Segmented;
use crate::components::split::{Axis, SplitPane};
use crate::components::toast::{Toast, ToastKind};
use crate::components::toggle::Toggle;
use crate::components::tooltip::Tooltip;
use crate::theme::{Theme, Themes};

/// Statuses shown as badges, one per colour.
const STATUSES: &[&str] = &[
    "backlog",
    "todo",
    "in_progress",
    "testing",
    "awaiting_approval",
    "blocked",
    "interrupted",
    "done",
];

/// Opens the gallery as the only window.
pub(crate) fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        crate::components::icon::install_fonts(cx);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Tako component gallery".into()),
                ..Default::default()
            }),
            app_id: Some("tako-gallery".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| Gallery::new(Themes::builtin(), window, cx))
        });
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("tako-app: can't open the gallery: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// A plain pane for the split demo.
struct Pane {
    theme: Arc<Theme>,
    label: &'static str,
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(self.theme.c.content))
            .text_color(hsla(self.theme.c.fg2))
            .text_size(px(12.0))
            .child(self.label)
    }
}

/// The gallery view: a theme list and the kit drawn in the chosen theme.
pub(crate) struct Gallery {
    themes: Themes,
    /// Index into `themes.all()`.
    pub(crate) selected: usize,
    toggle_on: bool,
    segment: usize,
    row: usize,
    field: Entity<TextInput>,
    search: Entity<TextInput>,
    split: Entity<SplitPane>,
}

impl Gallery {
    pub(crate) fn new(themes: Themes, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = themes
            .all()
            .first()
            .cloned()
            .unwrap_or_else(|| Arc::new(crate::theme::emergency()));
        let (field, search, split) = Self::entities(&theme, cx);
        Self {
            themes,
            selected: 0,
            toggle_on: true,
            segment: 0,
            row: 1,
            field,
            search,
            split,
        }
    }

    fn entities(
        theme: &Arc<Theme>,
        cx: &mut Context<Self>,
    ) -> (Entity<TextInput>, Entity<TextInput>, Entity<SplitPane>) {
        let field = cx.new(|cx| TextInput::new(theme, InputKind::Field, "Task title", cx));
        let search = cx.new(|cx| TextInput::new(theme, InputKind::Search, "Search", cx));
        let first = cx.new(|_| Pane {
            theme: Arc::clone(theme),
            label: "Left pane",
        });
        let second = cx.new(|_| Pane {
            theme: Arc::clone(theme),
            label: "Right pane, drag the divider",
        });
        let split =
            cx.new(|_| SplitPane::new(theme, Axis::Horizontal, first.into(), second.into()));
        (field, search, split)
    }

    /// The theme on show.
    pub(crate) fn theme(&self) -> Arc<Theme> {
        self.themes
            .all()
            .get(self.selected)
            .cloned()
            .unwrap_or_else(|| Arc::new(crate::theme::emergency()))
    }

    /// Shows the theme at `index`.
    pub(crate) fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.themes.all().len() {
            return;
        }
        self.selected = index;
        let theme = self.theme();
        let (field, search, split) = Self::entities(&theme, cx);
        self.field = field;
        self.search = search;
        self.split = split;
        cx.notify();
    }

    fn theme_list(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .id("themes")
            .flex()
            .flex_col()
            .gap(px(1.0))
            .w(px(200.0))
            .h_full()
            .p(px(8.0))
            .overflow_y_scroll()
            .bg(hsla(t.c.side))
            .border_r_1()
            .border_color(hsla(t.c.line));
        for (i, theme) in self.themes.all().iter().enumerate() {
            let detail = if theme.is_dark() { "Dark" } else { "Light" };
            list = list.child(
                ListRow::new(t, ("theme", i), theme.display_name.clone())
                    .detail(detail)
                    .selected(i == self.selected)
                    .on_click(cx.listener(move |this, _, _, cx| this.select(i, cx))),
            );
        }
        list.into_any_element()
    }

    #[allow(clippy::too_many_lines, reason = "one section per component, in order")]
    fn kit(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> AnyElement {
        let section = |title: &str| {
            div()
                .pt(px(14.0))
                .pb(px(6.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg3))
                .child(title.to_uppercase())
        };
        let row = || {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
        };

        let buttons = row()
            .child(Button::new(t, "b-plain", "Plain"))
            .child(Button::new(t, "b-primary", "Create task").kind(ButtonKind::Primary))
            .child(Button::new(t, "b-secondary", "Cancel").kind(ButtonKind::Secondary))
            .child(Button::new(t, "b-danger", "Delete").kind(ButtonKind::Danger))
            .child(
                Button::new(t, "b-shortcut", "New task")
                    .kind(ButtonKind::Primary)
                    .shortcut("⌘N"),
            )
            .child(Button::new(t, "b-disabled", "Disabled").disabled(true));

        let inputs = row()
            .child(div().w(px(240.0)).child(self.field.clone()))
            .child(div().w(px(200.0)).child(self.search.clone()));

        let controls = row()
            .child(Toggle::new(t, "toggle", self.toggle_on).on_toggle({
                let this = cx.entity().downgrade();
                move |on, _, cx| {
                    let _gone = this.update(cx, |g, cx| {
                        g.toggle_on = on;
                        cx.notify();
                    });
                }
            }))
            .child(Toggle::new(t, "toggle-off", false).disabled(true))
            .child(
                Segmented::new(t, "segment", ["Board", "List", "Timeline"], self.segment)
                    .on_select({
                        let this = cx.entity().downgrade();
                        move |i, _, cx| {
                            let _gone = this.update(cx, |g, cx| {
                                g.segment = i;
                                cx.notify();
                            });
                        }
                    }),
            );

        let mut statuses = row();
        for s in STATUSES {
            statuses = statuses.child(StatusBadge::new(t, *s));
        }
        let mut priorities = row();
        for p in 0..=4 {
            priorities = priorities.child(PriorityBadge::new(t, p));
        }
        priorities = priorities
            .child(CountBadge::new(t, 3))
            .child(CountBadge::new(t, 120))
            .child(Kbd::new(t, "⌘K"));

        let mut roles = row();
        for (i, role) in avatar::roles().iter().enumerate() {
            let color = avatar::COLORS
                .get(i % avatar::COLORS.len())
                .map_or("indigo", |(n, _)| *n);
            roles = roles.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(3.0))
                    .child(Avatar::new("tako", role, color).size(40.0).badge(true))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(hsla(t.c.fg3))
                            .child(role.clone()),
                    ),
            );
        }
        let mut characters = row();
        for (i, character) in avatar::characters().iter().enumerate() {
            let color = avatar::COLORS
                .get(i % avatar::COLORS.len())
                .map_or("indigo", |(n, _)| *n);
            characters = characters.child(Avatar::new(character, "developer", color).size(28.0));
        }

        let rows = div()
            .flex()
            .flex_col()
            .w(px(360.0))
            .child(
                ListRow::new(t, "row-0", "Fix the login redirect")
                    .leading(Avatar::new("ika", "developer", "teal"))
                    .detail("TAK-12")
                    .trailing(StatusBadge::new(t, "in_progress"))
                    .selected(self.row == 0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.row = 0;
                        cx.notify();
                    })),
            )
            .child(
                ListRow::new(t, "row-1", "Review the theme kit")
                    .leading(Avatar::new("maru", "reviewer", "violet"))
                    .detail("TAK-14")
                    .trailing(PriorityBadge::new(t, 1))
                    .selected(self.row == 1)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.row = 1;
                        cx.notify();
                    })),
            );

        let menu = Menu::new(
            t,
            vec![
                MenuItem::with_shortcut("Open", "⏎"),
                MenuItem::with_shortcut("Rename", "⌘R"),
                MenuItem::Separator,
                MenuItem::danger("Delete task"),
            ],
        )
        .highlighted(Some(1));

        let popovers = row()
            .items_start()
            .gap(px(16.0))
            .child(menu)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(Tooltip::preview(t, "Start takod", Some("⌘⇧S")).element())
                    .child(
                        div()
                            .id("hover-me")
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg2))
                            .child("Hover for a tooltip")
                            .tooltip(Tooltip::with_shortcut(t, "Live tooltip", Some("⌘T"))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(Toast::new(t, ToastKind::Success, "Task created"))
                    .child(Toast::new(t, ToastKind::Info, "takod restarted"))
                    .child(Toast::new(t, ToastKind::Error, "Merge failed")),
            );

        let ws = |code: &str| match code {
            "BE" => t.c.be,
            "FE" => t.c.fe,
            "PAY" => t.c.orange,
            _ => t.c.violet,
        };
        let task_cards = row().items_start().gap(px(10.0)).children(
            crate::tasks::card::samples()
                .into_iter()
                .enumerate()
                .map(|(i, c)| {
                    let avatars = div()
                        .flex()
                        .flex_row()
                        .children(c.agents.iter().enumerate().map(|(j, a)| {
                            div().when(j > 0, |d| d.ml(px(-5.0))).child(
                                Avatar::new(a, "developer", ["teal", "violet"][j % 2]).size(16.0),
                            )
                        }))
                        .into_any_element();
                    div()
                        .w(px(crate::tasks::COLUMN_W - 24.0))
                        .h(px(crate::tasks::CARD_H - 8.0))
                        .child(crate::tasks::card::card_face(t, &c, i == 3, &ws, avatars))
                }),
        );
        let origins = row()
            .child(OriginChip::new(
                t,
                "origin-inherited",
                Origin::Inherited("workspace".into()),
            ))
            .child(OriginChip::new(
                t,
                "origin-ai",
                Origin::Ai(Some("The task touches login UI and the auth API".into())),
            ))
            .child(OriginChip::new(t, "origin-override", Origin::Override).on_reset(|_, _| {}));
        let confirm = row()
            .items_start()
            .gap(px(16.0))
            .child(
                ConfirmDialog::new(
                    t,
                    "Archive Shop?",
                    "Its tasks leave the board and agents stop picking up its work.",
                    "Archive project",
                )
                .inline(),
            )
            .child(
                ConfirmDialog::new(
                    t,
                    "Publish TDD v4?",
                    "New runs use it; running tasks keep the version they started with.",
                    "Publish",
                )
                .safe()
                .inline(),
            );

        let card = Card::new(t).title("Card").child(
            div()
                .text_size(px(t.sizes.ui))
                .text_color(hsla(t.c.fg2))
                .child("Cards hold a group of facts, like a task's details."),
        );

        let states = row()
            .items_start()
            .child(panel(t, StateView::loading(t, "Connecting to takod")))
            .child(panel(
                t,
                StateView::empty(t, "No tasks yet", "Create one with ⌘N."),
            ))
            .child(panel(
                t,
                StateView::error(t, "Can't reach takod", "connection refused")
                    .action(Button::new(t, "retry", "Try again").kind(ButtonKind::Primary)),
            ));

        let typography = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .font(t.fonts.ui.clone())
                    .text_size(px(t.sizes.ui))
                    .text_color(hsla(t.c.fg))
                    .child(format!("UI {} pt: The quick brown fox", t.sizes.ui)),
            )
            .child(
                div()
                    .font(t.fonts.ui.clone())
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(t.c.fg2))
                    .child(format!("Small {} pt: secondary text", t.sizes.small)),
            )
            .child(
                div()
                    .font(t.fonts.mono.clone())
                    .text_size(px(t.sizes.mono))
                    .text_color(hsla(t.c.fg))
                    .child(format!("Mono {} pt: cargo xtask ci", t.sizes.mono)),
            );

        div()
            .id("kit")
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .p(px(20.0))
            .bg(hsla(t.c.content))
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg))
                    .child(format!("{} ({})", t.display_name, t.family)),
            )
            .child(Banner::new(t, "takod stopped. Reconnecting, try 2…"))
            .child(section("Type"))
            .child(typography)
            .child(section("Buttons"))
            .child(buttons)
            .child(section("Inputs"))
            .child(inputs)
            .child(section("Toggles and segmented controls"))
            .child(controls)
            .child(section("Status and priority badges"))
            .child(statuses)
            .child(div().h(px(8.0)))
            .child(priorities)
            .child(section("Avatars by role"))
            .child(roles)
            .child(div().h(px(8.0)))
            .child(characters)
            .child(section("List rows"))
            .child(rows)
            .child(section("Menus, tooltips and toasts"))
            .child(popovers)
            .child(section("Task cards"))
            .child(task_cards)
            .child(section("Setting origin"))
            .child(origins)
            .child(section("Confirmation popup"))
            .child(confirm)
            .child(section("Cards"))
            .child(div().w(px(360.0)).child(card))
            .child(section("Split panes"))
            .child(
                div()
                    .h(px(140.0))
                    .w(px(620.0))
                    .border_1()
                    .border_color(hsla(t.c.line))
                    .rounded(px(t.radii.panel))
                    .overflow_hidden()
                    .child(self.split.clone()),
            )
            .child(section("Loading, empty and error"))
            .child(states)
            .child(div().h(px(40.0)))
            .into_any_element()
    }
}

/// A bordered box holding a full-size state view.
fn panel(t: &Arc<Theme>, view: StateView) -> impl IntoElement {
    div()
        .w(px(240.0))
        .h(px(180.0))
        .rounded(px(t.radii.panel))
        .border_1()
        .border_color(hsla(t.c.line))
        .bg(hsla(t.c.win))
        .child(view)
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        div()
            .size_full()
            .flex()
            .flex_row()
            .font(t.fonts.ui.clone())
            .text_size(px(t.sizes.ui))
            .bg(hsla(t.c.win))
            .child(self.theme_list(&t, cx))
            .child(self.kit(&t, cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    #[gpui::test]
    fn the_gallery_draws_every_builtin_theme(cx: &mut TestAppContext) {
        let themes = Themes::builtin();
        let count = themes.all().len();
        let (gallery, cx) = cx.add_window_view(|window, cx| Gallery::new(themes, window, cx));
        let cx: &mut VisualTestContext = cx;
        for i in 0..count {
            gallery.update(cx, |g, cx| g.select(i, cx));
            cx.run_until_parked();
            let name = gallery.read_with(cx, |g, _| g.theme().name.clone());
            assert!(!name.is_empty());
            assert_eq!(gallery.read_with(cx, |g, _| g.selected), i);
        }
        // Out of range keeps the last one.
        gallery.update(cx, |g, cx| g.select(count, cx));
        assert_eq!(gallery.read_with(cx, |g, _| g.selected), count - 1);
    }
}
