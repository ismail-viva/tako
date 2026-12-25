//! The sidebar: project switcher, destinations with the Needs you count, and the cycle button.
//! Full shows labels and keys (232 px); icons only shows icons, with a red dot for Needs you
//! (60 px).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::actions::{Activate, CycleSidebar, SwitchProject};
use super::nav::{Destination, SECTIONS};
use super::state::PanelMode;
use crate::app::TakoApp;
use crate::components::badge::{CountBadge, Kbd};
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::components::tooltip::Tooltip;
use crate::keys::registry;
use crate::parts::Part;

/// Width with labels.
pub(crate) const FULL_WIDTH: f32 = 232.0;
/// Width with icons only.
pub(crate) const ICONS_WIDTH: f32 = 60.0;
/// The title bar's height, which the sidebar's top row matches.
pub(crate) const TOP: f32 = 52.0;

impl TakoApp {
    /// How the sidebar shows now. It is what you chose, but Needs you takes room from it in a
    /// narrow window: first its labels go, then it opens over the page from its button.
    pub(crate) fn sidebar_mode(&self) -> PanelMode {
        use crate::needs::page::{FULL_SIDEBAR, PHONE};
        // The first run is a window of its own: there is nothing to go to yet.
        if self.on_start() && self.no_projects() {
            return PanelMode::Hidden;
        }
        let chosen = self.shell.sidebar;
        if !self.on_needs() {
            return chosen;
        }
        match chosen {
            _ if self.width < PHONE && self.needs.menu => PanelMode::Full,
            _ if self.width < PHONE => PanelMode::Hidden,
            PanelMode::Full if self.width < FULL_SIDEBAR => PanelMode::Icons,
            other => other,
        }
    }

    /// How much of the window's width the sidebar takes.
    pub(crate) fn sidebar_width(&self) -> f32 {
        match self.sidebar_mode() {
            PanelMode::Full => FULL_WIDTH,
            PanelMode::Icons => ICONS_WIDTH,
            PanelMode::Hidden => 0.0,
        }
    }

    /// The Needs you count shown on the sidebar.
    #[must_use]
    pub(crate) fn needs_you(&self) -> u64 {
        self.store
            .counts
            .as_ref()
            .map_or(0, |c| c.pending_approvals)
    }

    pub(crate) fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let icons = self.sidebar_mode() == PanelMode::Icons;
        let mut nav = div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .px(px(10.0))
            .py(px(4.0));
        let mut row = 0;
        for section in SECTIONS {
            nav = nav.child(if icons {
                div().h(px(1.0)).mx(px(4.0)).my(px(8.0)).bg(hsla(t.c.line))
            } else {
                div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .pb(px(3.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg3))
                    .child(section.head)
            });
            for d in section.items {
                nav = nav.child(self.nav_row(*d, row, icons, cx));
                row += 1;
            }
        }
        let side = div()
            .id("sidebar")
            .w(px(self.sidebar_width()))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(t.glass.sidebar(t.c.side))
            .border_r_1()
            .border_color(hsla(t.c.line))
            .child(
                super::chrome::drag(div().id("sidebar-top"))
                    .debug_selector(|| "sidebar-top".to_owned())
                    .h(px(TOP))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .when(icons, |d| d.justify_center())
                    .px(px(18.0))
                    .children(super::chrome::traffic_lights("sidebar-lights")),
            )
            .child(self.switcher_button(icons, cx))
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(nav)
                    .when(!icons, |d| {
                        d.children(self.sidebar_workspaces())
                            .children(self.sidebar_agents(cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .when(icons, |d| d.justify_center())
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(hsla(t.c.line))
                    .child(
                        div()
                            .id("sidebar-cycle")
                            .p(px(4.0))
                            .rounded(px(t.radii.control))
                            .cursor_pointer()
                            .hover(|s| s.bg(hsla(t.c.hover)))
                            .tooltip(Tooltip::with_shortcut(
                                t,
                                format!("Sidebar: {}", self.shell.sidebar.next().label()),
                                self.key_hint("sidebar.cycle"),
                            ))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(CycleSidebar), cx);
                            })
                            .child(Icon::new(path::SIDE_LEFT, t.c.fg2).size(15.0)),
                    )
                    .when(!icons, |d| {
                        let pair = |key: Option<String>, what: &'static str| {
                            key.map(|k| {
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .ml(px(8.0))
                                    .text_size(px(11.0))
                                    .text_color(hsla(t.c.fg2))
                                    .child(Kbd::new(t, k))
                                    .child(what)
                            })
                        };
                        let leader = self.leader_button("side-leader", cx).map(|b| {
                            div()
                                .ml(px(4.0))
                                .text_size(px(11.0))
                                .text_color(hsla(t.c.fg2))
                                .child(b)
                        });
                        d.children(leader)
                            .children(pair(self.key_hint("palette.open"), "Commands"))
                    }),
            );
        self.part(Part::Sidebar, side).into_any_element()
    }

    /// A section head in the sidebar, with an optional button at its right.
    fn sidebar_head(&self, label: &'static str) -> gpui::Div {
        let t = &self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .px(px(18.0))
            .pt(px(14.0))
            .pb(px(4.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(t.c.fg3))
            .child(div().flex_1().child(label))
    }

    /// The current project's workspaces: colour, name, code and live sessions.
    fn sidebar_workspaces(&self) -> Option<AnyElement> {
        let t = &self.theme;
        let setup = self.store.setup.as_deref()?;
        let project = self.current_project()?;
        let text = |v: &serde_json::Value, k: &str| {
            v.get(k)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let mut list = div().flex().flex_col().gap(px(1.0)).px(px(10.0));
        let mut any = false;
        for w in setup
            .workspaces
            .iter()
            .filter(|w| text(w, "project_id") == project.id && text(w, "status") != "archived")
        {
            any = true;
            let code = text(w, "short_code");
            let colour =
                crate::theme::parse_color(&crate::components::avatar::color_hex(&text(w, "color")))
                    .unwrap_or(t.c.accent);
            let tail = format!(".{code}");
            let live = self
                .store
                .finder
                .rows
                .iter()
                .filter(|r| r.handle.ends_with(&tail) && crate::store::session_is_live(&r.status))
                .count();
            list = list.child(
                div()
                    .id(gpui::SharedString::from(format!("side-ws-{code}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(t.radii.control))
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(t.c.hover)))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(super::actions::GoProjects), cx);
                    })
                    .child(
                        div()
                            .size(px(10.0))
                            .flex_none()
                            .rounded(px(3.0))
                            .bg(hsla(colour)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(text(w, "name")))
                    .child(
                        div()
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.0))
                            .text_color(hsla(colour))
                            .child(code),
                    )
                    .when(live > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(hsla(t.c.fg3))
                                .child(live.to_string()),
                        )
                    }),
            );
        }
        any.then(|| {
            div()
                .child(self.sidebar_head("Workspaces"))
                .child(list)
                .into_any_element()
        })
    }

    /// What the agent called `name` does now, by the stage it is on.
    fn doing(&self, name: &str) -> Option<&'static str> {
        let tasks = self.store.board.as_ref().map_or(&[][..], |b| &b.tasks);
        let track = tasks
            .iter()
            .flat_map(|t| &t.tracks)
            .find(|k| k.agent == name && k.status == "running")?;
        Some(match track.stage.as_str() {
            "analyze" => "analyzing",
            "plan" => "planning",
            "build" => "building",
            "fix" => "fixing",
            "test" => "testing",
            "review" => "reviewing",
            "validate" => "validating",
            _ => "working",
        })
    }

    /// Every agent: avatar with a status dot, name and what it does now.
    fn sidebar_agents(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = &self.theme;
        let setup = self.store.setup.as_deref()?;
        let rows = crate::agents::model::roster(setup, self.store.work.as_deref(), false);
        if rows.is_empty() {
            return None;
        }
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .px(px(10.0))
            .pb(px(8.0));
        for a in rows {
            let live = self.store.work.as_deref().is_some_and(|w| {
                w.sessions
                    .iter()
                    .any(|s| s["agent_id"] == a.id.as_str() && s["status"] == "running")
            }) || self
                .store
                .finder
                .rows
                .iter()
                .any(|r| r.agent == a.name && r.status == "running");
            let (dot, ink, state) = match self.doing(&a.name) {
                Some(what) => (t.c.green, t.c.blue, what),
                None if live => (t.c.green, t.c.blue, "working"),
                None if a.status == "active" => (t.c.fg3, t.c.fg3, "idle"),
                None => (t.c.line2, t.c.fg3, "off"),
            };
            let id = a.id.clone();
            list = list.child(
                div()
                    .id(gpui::SharedString::from(format!("side-agent-{}", a.id)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(t.radii.control))
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(t.c.hover)))
                    .debug_selector(|| format!("side-agent-{}", a.id))
                    .on_click(cx.listener(move |app, e: &gpui::ClickEvent, _, cx| {
                        if e.click_count() > 1 {
                            app.open_agent(&id, None, cx);
                            return;
                        }
                        app.agents_pick(&id);
                        app.go_main(Destination::Agents, cx);
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .child(
                                crate::components::avatar::Avatar::new(
                                    &a.character,
                                    crate::agents::model::outfit(&a.role),
                                    &a.color,
                                )
                                .size(22.0),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .right(px(-2.0))
                                    .bottom(px(-2.0))
                                    .size(px(9.0))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(hsla(t.c.side))
                                    .bg(hsla(dot)),
                            ),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(a.name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.5))
                            .text_color(hsla(ink))
                            .child(state),
                    ),
            );
        }
        let add = div()
            .id("side-agent-add")
            .size(px(20.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(|s| s.bg(hsla(t.c.hover)))
            .on_click(cx.listener(|app, _, _, cx| {
                app.go_main(super::nav::Destination::Agents, cx);
            }))
            .child(Icon::new(path::PLUS, t.c.fg3).size(13.0));
        Some(
            div()
                .child(self.sidebar_head("Agents").child(add))
                .child(list)
                .into_any_element(),
        )
    }

    fn switcher_button(&self, icons: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let (name, sub) = match self.current_project() {
            Some(p) => (
                p.name.clone(),
                format!(
                    "{} · {} {}",
                    p.key,
                    p.workspaces,
                    if p.workspaces == 1 {
                        "workspace"
                    } else {
                        "workspaces"
                    }
                ),
            ),
            None => ("No project".into(), "Open a folder".into()),
        };
        let open = self.switcher_open;
        div().px(px(10.0)).pb(px(6.0)).child(
            div()
                .id("project-switcher")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .when(icons, |d| d.justify_center())
                .px(px(if icons { 0.0 } else { 8.0 }))
                .py(px(6.0))
                .rounded(px(t.radii.control))
                .cursor_pointer()
                .when(open, |d| d.bg(hsla(t.c.hover)))
                .hover(|s| s.bg(hsla(t.c.hover)))
                .tooltip(crate::components::tooltip::Tooltip::text(
                    t,
                    format!("{name} · switch project"),
                ))
                .on_click(cx.listener(|app, _, window, cx| {
                    if app.store.projects.is_empty() {
                        app.open_start(cx);
                    } else if app.switcher_open {
                        app.switcher_open = false;
                        cx.notify();
                    } else {
                        window.dispatch_action(Box::new(SwitchProject), cx);
                    }
                }))
                .child(
                    div()
                        .size(px(26.0))
                        .flex_none()
                        .rounded(px(7.0))
                        .bg(hsla(t.c.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(
                            path::TAKO,
                            gpui::Rgba {
                                r: 1.0,
                                g: 1.0,
                                b: 1.0,
                                a: 1.0,
                            },
                        )),
                )
                .when(!icons, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(hsla(t.c.fg2))
                                    .child(sub),
                            ),
                    )
                    .child(Icon::new(path::UPDOWN, t.c.fg3).size(12.0))
                }),
        )
    }

    /// The key hint for a destination, from the bindings.
    fn destination_hint(&self, d: Destination) -> Option<String> {
        registry::for_destination(d).and_then(|c| self.key_hint(&c.id()))
    }

    fn nav_row(
        &self,
        d: Destination,
        index: usize,
        icons: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = &self.theme;
        let hint = self.destination_hint(d);
        let on = self.shell.destination.sidebar_row() == d;
        let count = if d == Destination::NeedsYou {
            self.needs_you()
        } else {
            0
        };
        let icon = div()
            .relative()
            .flex()
            .child(Icon::new(
                d.icon(),
                if on { t.c.accent_fg } else { t.c.fg2 },
            ))
            .when(icons && count > 0, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(-7.0))
                        .left(px(9.0))
                        .child(CountBadge::new(t, count)),
                )
            });
        div()
            .id(d.label())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.0))
            .w_full()
            .when(icons, |el| el.justify_center())
            .px(px(if icons { 0.0 } else { 8.0 }))
            .py(px(5.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .when_some(self.nav_focus.get(index), |el, focus| el.track_focus(focus))
            .key_context("Focusable")
            .focus_visible(|s| s.border_color(hsla(t.c.accent_ring)))
            .when(
                self.parts.on == Some(Part::Sidebar) && self.parts.row == index,
                |el| el.border_color(hsla(t.c.accent)),
            )
            .when(on, |el| el.bg(hsla(t.c.sel)))
            .when(!on, |el| el.hover(|s| s.bg(hsla(t.c.hover))))
            .tooltip(Tooltip::with_shortcut(t, d.label(), hint.clone()))
            // Focus goes back to the window: left on the row, Enter on the screen it opened
            // would open the row again and not the screen's selection.
            .on_click(cx.listener(move |app, _, window, cx| {
                window.focus(&app.focus, cx);
                app.go_main(d, cx);
            }))
            .on_action(cx.listener(move |app, _: &Activate, window, cx| {
                window.focus(&app.focus, cx);
                app.go_main(d, cx);
            }))
            .child(icon)
            .when(!icons, |el| {
                let el = el.child(div().flex_1().truncate().child(d.label()));
                if count > 0 {
                    el.child(CountBadge::new(t, count))
                } else {
                    el.children(hint.map(|h| Kbd::new(t, h)))
                }
            })
    }
}
