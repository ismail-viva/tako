//! The Projects screen's drawing: the project list, the chosen project's
//! card, its workspace cards and its default agents. Name, description and verify command are
//! edited in place with the screen's forms; every action shows its key and takes a click.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement as _, IntoElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use serde_json::{Value, json};

use super::Tab;
use super::model::{self, AgentPick, Detail, Field, Form, FormKind, ListRow, WorkspaceCard};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::look::ws_color;
use crate::components::segmented::Segmented;
use crate::components::tooltip::Tooltip;
use crate::components::wash;
use crate::connection::SetupCall;
use crate::selection::SelectText as _;
use crate::shell::actions::key;
use crate::theme::Theme;

/// Narrower windows show the project list as a rail of key tiles.
pub(super) const NAV_ROOM: f32 = 900.0;
/// With this much room beside the list, a project's details and agents go beside its workspaces.
pub(super) const COLUMNS_ROOM: f32 = 1000.0;

/// A workspace card is at least this wide before another goes beside it.
const CARD_BASIS: f32 = 380.0;

/// The project list's width.
pub(super) const fn nav_width(small: bool) -> f32 {
    if small { 72.0 } else { 236.0 }
}

impl TakoApp {
    /// The project list on the left (the design's 236 px nav), or only its tiles when `small`.
    pub(super) fn projects_nav(
        &self,
        t: &Arc<Theme>,
        rows: &[ListRow],
        detail: Option<&Detail>,
        small: bool,
    ) -> AnyElement {
        let c = &t.c;
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, r) in rows.iter().enumerate() {
            let on = detail.is_some_and(|d| d.id == r.id);
            let id = r.id.clone();
            let pick = self.projects_click(move |app, _| app.projects_pick(&id));
            let plural = if r.workspaces == 1 { "" } else { "s" };
            list = list.child(
                div()
                    .id(("project-row", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .min_h(px(44.0))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(if on {
                        hsla(c.accent_ring)
                    } else {
                        gpui::transparent_black()
                    })
                    .when(r.archived, |d| d.opacity(0.55))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(key_tile(t, &r.key))
                    .when(small, |d| d.tooltip(Tooltip::text(t, r.name.clone())))
                    .when(!small, |row| {
                        row.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(c.fg))
                                        .truncate()
                                        .child(r.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(hsla(c.fg2))
                                        .truncate()
                                        .child(if r.archived {
                                            "Archived".to_owned()
                                        } else {
                                            format!("{} workspace{plural}", r.workspaces)
                                        }),
                                ),
                        )
                    }),
            );
        }
        let add = div()
            .id("projects-add")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .mt(px(4.0))
            .px(px(10.0))
            .h(px(36.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(hsla(c.accent_fg))
            .hover(|s| s.bg(hsla(c.hover)))
            .cursor_pointer()
            .on_click(self.projects_click(|app, cx| {
                app.projects_open(Form::new_project(), cx);
            }))
            // As wide as a project's tile, so the label lines up with the names.
            .child(
                div()
                    .w(px(30.0))
                    .flex()
                    .flex_none()
                    .justify_center()
                    .child(Icon::new(path::PLUS, c.accent_fg).size(14.0)),
            )
            .when(small, |d| {
                d.tooltip(Tooltip::with_shortcut(t, "Add project", Some("a")))
            })
            .when(!small, |d| {
                d.child(div().flex_1().child("Add project"))
                    .child(Kbd::new(t, "a"))
            });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(nav_width(small)))
            .h_full()
            .bg(t.glass.pane(c.win))
            .border_r_1()
            .border_color(hsla(c.line))
            .px(px(10.0))
            .py(px(14.0))
            .when(!small, |nav| {
                nav.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .pb(px(10.0))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(c.fg))
                                .child("Projects"),
                        )
                        .child(div().text_color(hsla(c.fg3)).child(rows.len().to_string()))
                        .child(div().flex_1())
                        .child(Kbd::new(
                            t,
                            if self.projects_ui.tab == Tab::Overview {
                                "j k"
                            } else {
                                "[ ]"
                            },
                        )),
                )
            })
            .child(
                div()
                    .id("project-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list)
                    .child(add),
            )
            .when(!small, |nav| {
                nav.child(
                    div()
                        .px(px(10.0))
                        .pt(px(8.0))
                        .text_size(px(11.5))
                        .line_height(px(17.0))
                        .text_color(hsla(c.fg2))
                        .child(
                            "Agents are global. A project only picks which agents it tries first \
                         for each role.",
                        ),
                )
            })
            .into_any_element()
    }

    /// The tabs above a chosen project.
    fn projects_tabs(&self, t: &Arc<Theme>) -> AnyElement {
        let at = Tab::ALL
            .iter()
            .position(|x| *x == self.projects_ui.tab)
            .unwrap_or(0);
        let weak = self.projects_ui.weak.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                Segmented::new(t, "project-tabs", Tab::ALL.map(Tab::label), at).on_select(
                    move |i, _, cx| {
                        if let Some(this) = &weak {
                            let _gone = this.update(cx, |app, cx| {
                                app.projects_tab(Tab::ALL.get(i).copied().unwrap_or_default(), cx);
                            });
                        }
                    },
                ),
            )
            .child(Kbd::new(t, "t"))
            .into_any_element()
    }

    /// A tab drawn by Settings (Sources or Delivery), under the tabs.
    pub(super) fn projects_pane(&self, t: &Arc<Theme>, body: AnyElement) -> AnyElement {
        div()
            .id("project-pane")
            .size_full()
            .overflow_y_scroll()
            .child(
                page()
                    .child(self.projects_tabs(t))
                    // Rows of a label and its value read badly any wider.
                    .child(div().w_full().max_w(px(940.0)).child(body)),
            )
            .into_any_element()
    }

    /// The chosen project: its card, workspaces and default agents, in two `columns` or one.
    pub(super) fn projects_main(&self, t: &Arc<Theme>, d: &Detail, columns: bool) -> AnyElement {
        let c = &t.c;
        let banner = (d.workspaces.is_empty() && !d.id.is_empty()).then(|| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(t.radii.panel))
                .bg(wash(c.orange, 0.10))
                .border_1()
                .border_color(wash(c.orange, 0.35))
                .child(Icon::new(path::ALERT, c.orange).size(14.0))
                .child(div().flex_1().text_color(hsla(c.fg)).child(
                    "Add a workspace before this project's first task. Tako checks for one when \
                     a task is created.",
                ))
                .child(Kbd::new(t, "w"))
        });
        let archive = self.projects_click(|app, cx| app.archive_selected(cx));
        let top = (!d.id.is_empty()).then(|| {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(self.projects_tabs(t))
                .child(
                    Button::new(
                        t,
                        "project-archive",
                        if d.archived {
                            "Un-archive project"
                        } else {
                            "Archive project"
                        },
                    )
                    .kind(ButtonKind::Secondary)
                    .icon(path::ARCHIVE)
                    .shortcut("x")
                    .on_click(move |e, w, cx| archive(e, w, cx)),
                )
        });
        let stack = || div().flex().flex_col().gap(px(14.0));
        let workspaces = stack()
            .child(section_title(
                t,
                path::FOLDER_OPEN,
                "Workspaces",
                "one git checkout each",
                &[("[ ]", "pick"), ("v", "edit"), ("w", "add")],
            ))
            .child(self.workspace_grid(t, d));
        let agents = stack()
            .child(section_title(
                t,
                path::AGENTS,
                "Default agents",
                "",
                &[("r", "row"), ("1–9", "toggle")],
            ))
            .child(self.agent_card(t, d));
        let card = self.project_card(t, d);
        let body = if columns {
            let details = stack()
                .child(section_title(t, path::PROJECTS, "Details", "", &[]))
                .child(card);
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(20.0))
                .child(
                    stack()
                        .flex_none()
                        .w(relative(0.33))
                        .min_w(px(380.0))
                        .gap(px(24.0))
                        .child(details)
                        .child(agents),
                )
                .child(workspaces.flex_1().min_w_0())
        } else {
            stack()
                .gap(px(24.0))
                .child(card)
                .child(workspaces)
                .child(agents)
        };
        div()
            .id("project-detail")
            .size_full()
            .overflow_y_scroll()
            .child(page().children(top).children(banner).child(body))
            .into_any_element()
    }

    /// The open form that fills in these details: the new project's, or this project's edit.
    fn editing_project(&self, d: &Detail) -> Option<&Form> {
        self.projects_ui.form.as_ref().filter(|f| match &f.kind {
            FormKind::NewProject => d.id.is_empty(),
            FormKind::EditProject { id } => *id == d.id,
            _ => false,
        })
    }

    /// A form field as an input; a click focuses it.
    fn form_cell(
        &self,
        t: &Arc<Theme>,
        form: &Form,
        field: Field,
        id: SharedString,
        small: bool,
    ) -> gpui::Stateful<Div> {
        let focus_it = self.projects_click(move |app, _| {
            if let Some(form) = app.projects_ui.form.as_mut() {
                form.focus_on(field);
            }
        });
        let mut text = input(
            t,
            form.get(field),
            field.placeholder(),
            form.focused() == field,
            small,
        );
        if field.mono() {
            text = text.font(t.fonts.mono.clone());
        }
        div().id(id).cursor_text().on_click(focus_it).child(text)
    }

    /// The project's card: name, key prefix and description as fields (a click edits them in
    /// place), then how many tasks run at once.
    fn project_card(&self, t: &Arc<Theme>, d: &Detail) -> Div {
        let c = &t.c;
        let editing = self.editing_project(d);
        let value = |field: Field, saved: &str| editing.map_or(saved, |f| f.get(field)).to_owned();
        let focused = |field: Field| editing.is_some_and(|f| f.focused() == field);
        let edit = |field: Field| self.projects_click(move |app, cx| app.projects_edit(field, cx));
        let name = div()
            .id("pj-name")
            .cursor_text()
            .on_click(edit(Field::Name))
            .child(
                input(
                    t,
                    &value(Field::Name, &d.name),
                    "Project name",
                    focused(Field::Name),
                    false,
                )
                .font_weight(FontWeight::SEMIBOLD),
            );
        let key = match editing.filter(|f| f.kind == FormKind::NewProject) {
            Some(f) => self.form_cell(t, f, Field::KeyPrefix, "pj-key".into(), false),
            None => div()
                .id("pj-key")
                .tooltip(Tooltip::text(t, "The key prefix never changes"))
                .child(
                    input(t, &d.key, "", false, false)
                        .font(t.fonts.mono.clone())
                        .text_color(hsla(c.fg2)),
                ),
        };
        let description = div()
            .id("pj-desc")
            .cursor_text()
            .on_click(edit(Field::Description))
            .child(input(
                t,
                &value(Field::Description, &d.description),
                "What agents should know about this project",
                focused(Field::Description),
                false,
            ));
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(16.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        labeled(t, "Project name", Some("e"), name)
                            .flex_1()
                            .flex_basis(px(180.0))
                            .min_w_0(),
                    )
                    .child(labeled(t, "Key prefix", None, key).w(px(120.0)).flex_none()),
            )
            .child(labeled(t, "Description", None, description))
            .when(
                editing.is_some_and(|f| f.kind == FormKind::NewProject),
                |d| {
                    d.child(
                        div().text_size(px(11.5)).text_color(hsla(c.fg3)).child(
                            "Tasks get keys from the prefix, like SHOP-12. It never changes.",
                        ),
                    )
                },
            )
            .children(editing.map(|f| self.edit_bar(t, f, "pj")))
            // A new project starts with the default; it is set once the project is saved.
            .when(!d.id.is_empty(), |card| card.child(self.parallel_row(t, d)))
    }

    /// Save and Cancel under a form edited in place, with its refusal if any.
    fn edit_bar(&self, t: &Arc<Theme>, form: &Form, ids: &'static str) -> Div {
        let c = &t.c;
        let note = match &form.error {
            Some(e) => div()
                .flex_1()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .child(e.message.clone()),
            None => div()
                .flex_1()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .text_color(hsla(c.fg3))
                .when(form.fields.len() > 1, |d| {
                    d.child(Kbd::new(t, "tab")).child("next field")
                }),
        };
        let cancel = self.projects_click(|app, cx| app.projects_close(cx));
        let save = self.projects_click(|app, cx| app.projects_submit(cx));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(note)
            .child(
                Button::new(t, SharedString::from(format!("{ids}-cancel")), "Cancel")
                    .kind(ButtonKind::Plain)
                    .shortcut("esc")
                    .on_click(move |e, w, cx| cancel(e, w, cx)),
            )
            .child(
                Button::new(
                    t,
                    SharedString::from(format!("{ids}-save")),
                    if form.submitting { "Saving…" } else { "Save" },
                )
                .kind(ButtonKind::Primary)
                .disabled(form.submitting)
                .shortcut("⏎")
                .on_click(move |e, w, cx| save(e, w, cx)),
            )
    }

    /// Tasks at once: what it means on the left, − n + on the right.
    fn parallel_row(&self, t: &Arc<Theme>, d: &Detail) -> Div {
        let c = &t.c;
        let step = |label: &'static str, n: u32, ix: &'static str| {
            let id = d.id.clone();
            let set = self.projects_click(move |app, cx| {
                app.projects_send(model::update(&id, "max_parallel_tasks", json!(n)), cx);
            });
            let b = div()
                .id(ix)
                .flex()
                .items_center()
                .justify_center()
                .w(px(30.0))
                .h_full()
                .text_size(px(15.0))
                .child(label);
            // At its limit the button does nothing.
            if n == d.parallel {
                b.text_color(hsla(c.fg3)).opacity(0.5)
            } else {
                b.text_color(hsla(c.fg))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .on_click(set)
            }
        };
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .pt(px(14.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(160.0))
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(c.fg))
                            .child("Tasks at once"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child("More tasks than this wait in the queue."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.0))
                    .child(Kbd::new(t, "+ −"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .h(px(30.0))
                            .rounded(px(t.radii.input))
                            .overflow_hidden()
                            .bg(hsla(c.content))
                            .border_1()
                            .border_color(hsla(c.line2))
                            .child(step("−", d.parallel.saturating_sub(1).max(1), "par-less"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(36.0))
                                    .h_full()
                                    .border_l_1()
                                    .border_r_1()
                                    .border_color(hsla(c.line2))
                                    .font(t.fonts.mono.clone())
                                    .text_color(hsla(c.fg))
                                    .child(d.parallel.to_string()),
                            )
                            .child(step("+", (d.parallel + 1).min(50), "par-more")),
                    ),
            )
    }

    /// The workspace cards, two a row where they fit, then the add button.
    fn workspace_grid(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        if d.id.is_empty() {
            return after_saved(t);
        }
        let picked = self
            .projects_ui
            .workspace
            .min(d.workspaces.len().saturating_sub(1));
        let agent = d.agents.first().map_or("nova", |a| a.code.as_str());
        let mut tiles: Vec<AnyElement> = d
            .workspaces
            .iter()
            .enumerate()
            .map(|(i, w)| self.workspace_card(t, d, w, i, i == picked, agent))
            .collect();
        let id = d.id.clone();
        let add = self.projects_click(move |app, cx| {
            if let Some(d) = app.projects_detail().filter(|d| d.id == id) {
                app.projects_open(Form::add_workspace(&d), cx);
            }
        });
        let adding = self.projects_ui.form.as_ref().filter(
            |f| matches!(&f.kind, FormKind::AddWorkspace { project_id, .. } if *project_id == d.id),
        );
        if let Some(form) = adding {
            tiles.push(self.add_workspace_card(t, form));
        } else {
            tiles.push(
                div()
                    .id("ws-add")
                    .flex_1()
                    .flex_basis(px(CARD_BASIS))
                    .min_w_0()
                    .self_start()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(16.0))
                    .h(px(48.0))
                    .rounded(px(t.radii.window))
                    .border_1()
                    .border_dashed()
                    .border_color(hsla(c.line2))
                    .text_color(hsla(c.fg2))
                    .hover(|s| s.bg(hsla(c.hover)).text_color(hsla(c.fg)))
                    .cursor_pointer()
                    .on_click(add)
                    .child(Icon::new(path::PLUS, c.fg2).size(14.0))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Add workspace"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg3))
                            .child("Another repo: a service, the docs, infra"),
                    )
                    .child(Kbd::new(t, "w"))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(12.0))
            .children(tiles)
            .into_any_element()
    }

    /// The card that adds a workspace, in the grid: the form's fields, Browse…, Save, Cancel.
    fn add_workspace_card(&self, t: &Arc<Theme>, form: &Form) -> AnyElement {
        let c = &t.c;
        let mut rows = div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .mt(px(10.0))
            .text_size(px(12.0));
        for (field, _) in &form.fields {
            let id = SharedString::from(format!("ws-new-{}", field.label()));
            let cell = self.form_cell(t, form, *field, id, true);
            let control = if *field == Field::Path {
                let choose = self.projects_click(|app, cx| app.projects_choose_folder(cx));
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .w_full()
                    .min_w_0()
                    .child(cell.flex_1().min_w_0())
                    .child(
                        Button::new(t, "projects-form-choose", "Browse…")
                            .kind(ButtonKind::Secondary)
                            .shortcut(key("⌘O", "⌃O"))
                            .on_click(move |e, w, cx| choose(e, w, cx)),
                    )
                    .into_any_element()
            } else {
                cell.w_full().min_w_0().into_any_element()
            };
            rows = rows.child(ws_row(t, field.label(), control));
        }
        div()
            .id("ws-new")
            .flex_1()
            .flex_basis(px(CARD_BASIS))
            .min_w_0()
            .self_start()
            .flex()
            .flex_col()
            .px(px(16.0))
            .py(px(14.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(c.accent_ring))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child("Add workspace"),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg3))
                    .child(
                        "Tako works in worktrees beside the checkout, so its own branch is left \
                         alone.",
                    ),
            )
            .child(rows)
            .child(div().mt(px(8.0)).child(self.edit_bar(t, form, "ws-new")))
            .into_any_element()
    }

    /// One workspace card (the design's `.wscard`).
    fn workspace_card(
        &self,
        t: &Arc<Theme>,
        d: &Detail,
        w: &WorkspaceCard,
        i: usize,
        picked: bool,
        agent: &str,
    ) -> AnyElement {
        let c = &t.c;
        let colour = ws_color(t, &w.color);
        let wi = i;
        let pick = self.projects_click(move |app, _| app.projects_ui.workspace = wi);
        let fixed = |value: &str, placeholder: &str, mono: bool, width: Option<f32>, ix: &str| {
            div()
                .id(SharedString::from(format!("ws-{ix}-{i}")))
                .when_some(width, |d, wd| d.w(px(wd)))
                .when(width.is_none(), |d| d.w_full().min_w_0())
                .tooltip(Tooltip::text(t, "Set when the workspace was added"))
                .child(
                    input(t, value, placeholder, false, true)
                        .when(mono, |d| d.font(t.fonts.mono.clone())),
                )
        };
        let grid = div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .mt(px(10.0))
            .text_size(px(12.0))
            .child(ws_row(
                t,
                "Short code",
                fixed(&w.short_code, "", true, Some(90.0), "code"),
            ))
            .child(ws_row(t, "Path", fixed(&w.path, "", true, None, "path")))
            .child(ws_row(
                t,
                "Name",
                self.ws_field(t, w, i, Field::WorkspaceName, &w.name, true),
            ))
            .child(ws_row(
                t,
                "About",
                self.ws_field(t, w, i, Field::About, &w.about, true),
            ))
            .child(ws_row(
                t,
                "Branch",
                self.ws_field(t, w, i, Field::Branch, &w.branch, true),
            ))
            .child(ws_row(
                t,
                "Verify",
                self.ws_field(t, w, i, Field::Verify, &w.verify, w.verify_own),
            ))
            .child(ws_row(t, "Colour", self.colour_swatches(t, w, i)))
            .child(ws_group(t, "Branches and merge"));
        let mut grid = grid;
        for (field, value, own) in &w.extra {
            if *field == Field::Health {
                grid = grid.child(ws_group(t, "After merge"));
            }
            grid = grid.child(ws_row(
                t,
                field.label(),
                self.ws_field(t, w, i, *field, value, *own),
            ));
        }
        let open_types = self.projects_click(|app, cx| {
            app.settings_ui.section = crate::settings::model::TYPES;
            app.go(crate::shell::nav::Destination::Settings, cx);
        });
        let flows = if w.workflows.is_empty() {
            "Each type inherits".to_owned()
        } else {
            w.workflows
                .iter()
                .map(|(ty, wf)| format!("{ty} → {wf}"))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let grid = grid.child(ws_group(t, "Workflows")).child(ws_row(
            t,
            "Per type",
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(if w.workflows.is_empty() {
                            t.c.fg3
                        } else {
                            t.c.fg
                        }))
                        .child(flows),
                )
                .child(
                    Button::new(
                        t,
                        SharedString::from(format!("ws-flows-{i}")),
                        "Set in Task types",
                    )
                    .kind(ButtonKind::Secondary)
                    .on_click(move |e, w, cx| open_types(e, w, cx)),
                ),
        ));
        let editing = self
            .projects_ui
            .form
            .as_ref()
            .filter(|f| matches!(&f.kind, FormKind::Workspace { id, .. } if *id == w.id));
        div()
            .id(("ws-card", i))
            .relative()
            .flex_1()
            .flex_basis(px(CARD_BASIS))
            .min_w_0()
            .flex()
            .flex_col()
            .px(px(16.0))
            .py(px(14.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(if picked { c.accent_ring } else { c.line }))
            .on_click(pick)
            .child(
                div()
                    .absolute()
                    // Between the rounded corners, which would not clip it.
                    .left_0()
                    .top(px(t.radii.window))
                    .bottom(px(t.radii.window))
                    .w(px(3.0))
                    .rounded_r(px(3.0))
                    .bg(hsla(colour)),
            )
            .child(self.workspace_head(t, w, i, colour))
            .child(grid)
            .children(editing.map(|f| div().mt(px(8.0)).child(self.edit_bar(t, f, "ws"))))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .mt(px(10.0))
                    .font(t.fonts.mono.clone())
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .child("Handles look like ")
                    .child(
                        div()
                            .text_color(hsla(colour))
                            .child(format!("{agent}@{}-12.{}", d.key, w.short_code)),
                    ),
            )
            .into_any_element()
    }

    /// A card's top line: colour square, name, status pill, remove.
    fn workspace_head(
        &self,
        t: &Arc<Theme>,
        w: &WorkspaceCard,
        i: usize,
        colour: gpui::Rgba,
    ) -> Div {
        let c = &t.c;
        let (pill, pill_fg) = match w.status.as_str() {
            "active" => ("Active", c.green),
            "missing" => ("Missing", c.orange),
            _ => ("Archived", c.gray),
        };
        let name = w.name.clone();
        let remove = self.projects_click(move |app, cx| app.projects_archive_workspace(&name, cx));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .size(px(12.0))
                    .rounded(px(4.0))
                    .bg(hsla(colour)),
            )
            .child(
                div()
                    .id(("ws-name", i))
                    .flex_1()
                    .min_w_0()
                    .px(px(6.0))
                    .ml(px(-6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .tooltip(Tooltip::text(t, "Set when the workspace was added"))
                    .child(w.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(20.0))
                    .px(px(8.0))
                    .rounded(px(10.0))
                    .bg(wash(pill_fg, 0.15))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(pill_fg))
                    .child(pill),
            )
            .child(
                div()
                    .id(("ws-remove", i))
                    .flex_none()
                    .p(px(3.0))
                    .rounded(px(5.0))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .tooltip(Tooltip::text(t, format!("Remove {}", w.name)))
                    .on_click(remove)
                    .child(Icon::new(path::CLOSE, c.fg3).size(12.0)),
            )
    }

    /// The verify command: a click (or v) edits it in place.
    /// One editable row of the workspace sheet: the shown value, or the sheet's input while
    /// its form is open. A click opens the form on this field.
    fn ws_field(
        &self,
        t: &Arc<Theme>,
        w: &WorkspaceCard,
        i: usize,
        field: Field,
        shown: &str,
        own: bool,
    ) -> Div {
        let c = &t.c;
        let form = self
            .projects_ui
            .form
            .as_ref()
            .filter(|f| matches!(&f.kind, FormKind::Workspace { id, .. } if *id == w.id));
        let text = form.map_or(shown, |f| f.get(field));
        let focused = form.is_some_and(|f| f.focused() == field);
        let card = w.clone();
        let edit = self.projects_click(move |app, cx| {
            app.projects_ui.workspace = i;
            let open =
                app.projects_ui.form.as_mut().filter(
                    |f| matches!(&f.kind, FormKind::Workspace { id, .. } if *id == card.id),
                );
            match open {
                Some(f) => f.focus_on(field),
                None => app.projects_open(Form::workspace(&card, field), cx),
            }
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id(SharedString::from(format!("ws-{}-{i}", field.label())))
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .on_click(edit)
                    .child(
                        input(t, text, field.placeholder(), focused, true)
                            .when(field.mono(), |d| d.font(t.fonts.mono.clone()))
                            .when(form.is_none() && !own, |d| d.text_color(hsla(c.fg3))),
                    ),
            )
            .when(form.is_none() && !own && !shown.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child("inherited"),
                )
            })
    }

    /// The design palette as round swatches; the workspace's own is ringed.
    fn colour_swatches(&self, t: &Arc<Theme>, w: &WorkspaceCard, i: usize) -> Div {
        let mut row = div().flex().flex_row().items_center().gap(px(6.0));
        for (j, hex) in model::WS_COLOURS.iter().enumerate() {
            let on = w.color.eq_ignore_ascii_case(hex);
            let shown = ws_color(t, hex);
            let id = w.id.clone();
            let set = self.projects_click(move |app, cx| {
                app.projects_send(
                    SetupCall::UpdateWorkspace(tako_proto::setup::UpdateParams {
                        id: id.clone(),
                        fields: serde_json::Map::from_iter([(
                            "color".to_owned(),
                            serde_json::json!(hex),
                        )]),
                    }),
                    cx,
                );
            });
            row = row.child(
                div()
                    .id(SharedString::from(format!("ws-colour-{i}-{j}")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.0))
                    .rounded_full()
                    .border_2()
                    .border_color(if on {
                        hsla(shown)
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .on_click(set)
                    .child(
                        div()
                            .size(px(if on { 14.0 } else { 16.0 }))
                            .rounded_full()
                            .bg(hsla(shown))
                            .border_1()
                            .border_color(wash(t.c.fg, 0.15)),
                    ),
            );
        }
        row
    }

    /// The lead row and one row a role, each agent a chip with its avatar.
    fn agent_card(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        if d.id.is_empty() {
            return after_saved(t);
        }
        let focused = self.projects_ui.role;
        // The label and its note over the chips, so the chips get the whole width.
        let row = |ix: usize, label: &'static str, items: Div, note: Option<String>| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(hsla(c.line))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(if focused == ix { c.accent_fg } else { c.fg2 }))
                                .child(label),
                        )
                        .children(note.map(|n| {
                            div()
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(hsla(c.fg3))
                                .child(n)
                        })),
                )
                .child(items)
        };
        let mut lead = div().flex().flex_row().flex_wrap().gap(px(6.0));
        for (i, a) in d.agents.iter().enumerate() {
            let id = d.id.clone();
            let on = d.lead.as_deref() == Some(a.id.as_str());
            let agent = a.id.clone();
            let set = self.projects_click(move |app, cx| {
                let value = if on { Value::Null } else { json!(agent) };
                app.projects_send(model::update(&id, "lead_agent_id", value), cx);
            });
            let key = (focused == 0 && i < 9).then_some(i + 1);
            lead = lead.child(
                self.agent_chip(t, format!("lead-{i}"), a, on, key)
                    .on_click(set),
            );
        }
        let mut card = div()
            .flex()
            .flex_col()
            .px(px(16.0))
            .py(px(4.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(c.line))
            .child(row(0, "Lead", lead, None));
        for (ri, r) in d.roles.iter().enumerate() {
            let ix = ri + 1;
            let mut items = div().flex().flex_row().flex_wrap().gap(px(6.0));
            for (i, a) in r.offered.iter().enumerate() {
                let on = r.chosen.iter().any(|(_, id)| *id == a.id);
                let agent = a.id.clone();
                let detail = d.clone();
                let set = self.projects_click(move |app, cx| {
                    if let Some(call) = model::toggle_role(&detail, ri, &agent) {
                        app.projects_send(call, cx);
                    }
                });
                let key = (focused == ix && i < 9).then_some(i + 1);
                items = items.child(
                    self.agent_chip(t, format!("role-{ri}-{i}"), a, on, key)
                        .on_click(set),
                );
            }
            card = card.child(row(ix, r.label, items, role_note(d, r)));
        }
        card.child(
            div()
                .py(px(9.0))
                .text_size(px(11.5))
                .text_color(hsla(c.fg2))
                .child(
                    "Changing an agent here changes it in every project. Edit agents under Agents.",
                ),
        )
        .into_any_element()
    }

    /// An agent as a chip: avatar, name, and its number key while its row is picked.
    fn agent_chip(
        &self,
        t: &Arc<Theme>,
        id: String,
        a: &AgentPick,
        on: bool,
        key: Option<usize>,
    ) -> gpui::Stateful<Div> {
        pill_chip(t, on)
            .id(SharedString::from(id))
            .h(px(24.0))
            .pl(px(3.0))
            .text_size(px(12.0))
            .child(self.agent_avatar(&a.code, 18.0))
            .child(a.name.clone())
            .children(key.map(|n| Kbd::new(t, n.to_string())))
    }
}

/// The column every tab draws in: as wide as the window leaves it.
fn page() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .w_full()
        .px(px(28.0))
        .pt(px(16.0))
        .pb(px(30.0))
}

/// What a section shows while the project is still being filled in.
fn after_saved(t: &Theme) -> AnyElement {
    div()
        .text_size(px(12.0))
        .text_color(hsla(t.c.fg3))
        .child("Added once the project is saved.")
        .into_any_element()
}

/// Which agents a role tries, in order, when there's more than one; or that any will do.
fn role_note(d: &Detail, r: &model::RoleRow) -> Option<String> {
    match r.chosen.len() {
        0 => Some("any agent with this role".into()),
        1 => None,
        _ => {
            let names: Vec<&str> = r
                .chosen
                .iter()
                .filter_map(|(_, id)| d.agents.iter().find(|a| a.id == *id))
                .map(|a| a.name.as_str())
                .collect();
            Some(format!("tried in this order: {}", names.join(", ")))
        }
    }
}

/// The design's `.chip`: rounded, raised; accent wash when on.
fn pill_chip(t: &Theme, on: bool) -> Div {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(hsla(if on { c.accent_ring } else { c.line2 }))
        .bg(hsla(if on { c.accent_soft } else { c.raised2 }))
        .text_color(hsla(if on { c.fg } else { c.fg2 }))
        .hover(|s| s.text_color(hsla(c.fg)))
        .cursor_pointer()
}

/// A project's key in its 30 px accent tile (the design's `.pjic`).
fn key_tile(t: &Theme, key: &str) -> Div {
    let short: String = key.chars().take(4).collect();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(30.0))
        .rounded(px(8.0))
        .bg(hsla(t.c.accent))
        .font(t.fonts.mono.clone())
        .text_size(px(9.5))
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::white())
        .child(short)
}

/// A text field drawn from `text` (the screen takes the keys): the design's `.field`, or
/// `.field.sm` when `small`; a caret while `focused`, the placeholder while empty.
fn input(t: &Theme, text: &str, placeholder: &str, focused: bool, small: bool) -> Div {
    let c = &t.c;
    let caret = || {
        div()
            .flex_none()
            .w(px(1.5))
            .h(px(if small { 13.0 } else { 15.0 }))
            .bg(hsla(c.accent_fg))
    };
    let base = div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .px(px(if small { 8.0 } else { 10.0 }))
        .h(px(if small { 28.0 } else { 34.0 }))
        .rounded(px(if small { 6.0 } else { 7.0 }))
        .bg(hsla(c.content))
        .border_1()
        .border_color(hsla(if focused { c.accent_ring } else { c.line2 }))
        .when(small, |d| d.text_size(px(12.0)))
        .when(!focused, |d| d.hover(|s| s.border_color(hsla(c.fg3))));
    if text.is_empty() {
        base.when(focused, |d| d.child(caret()))
            .when(!placeholder.is_empty(), |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(c.fg3))
                        .child(placeholder.to_owned()),
                )
            })
    } else {
        base.child(
            div()
                .min_w_0()
                .flex_shrink_1()
                .truncate()
                .child(text.to_owned()),
        )
        .when(focused, |d| d.child(caret()))
    }
}

/// A field's caption over it (the design's `.fl`), with its key when it has one.
fn labeled(
    t: &Arc<Theme>,
    label: &'static str,
    keys: Option<&'static str>,
    field: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.fg2))
                .child(label)
                .children(keys.map(|k| Kbd::new(t, k))),
        )
        .child(field)
}

/// A workspace card's row: a 74 px caption, then the control.
/// A small heading between groups of workspace rows.
fn ws_group(t: &Theme, title: &'static str) -> Div {
    div()
        .mt(px(6.0))
        .pt(px(8.0))
        .border_t_1()
        .border_color(hsla(t.c.line))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg3))
        .child(title.to_uppercase())
}

fn ws_row(t: &Theme, label: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .w(px(96.0))
                .flex_none()
                .text_color(hsla(t.c.fg2))
                .child(label),
        )
        .child(div().flex_1().min_w_0().flex().flex_row().child(control))
}

/// A section heading (the design's `.ctitle`): icon, title, a dim note, its keys at the right.
fn section_title(
    t: &Arc<Theme>,
    icon: Glyph,
    title: &'static str,
    note: &'static str,
    keys: &[(&'static str, &'static str)],
) -> Div {
    let c = &t.c;
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(20.0))
        .text_size(px(11.5))
        .child(Icon::new(icon, c.fg2).size(14.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg2))
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.fg3))
                .child(note),
        );
    for (k, what) in keys {
        row = row
            .child(Kbd::new(t, *k))
            .child(div().text_color(hsla(c.fg3)).child(*what));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::super::model::{Detail, RoleRow};
    use super::{AgentPick, role_note};

    fn agent(id: &str, name: &str) -> AgentPick {
        AgentPick {
            id: id.into(),
            name: name.into(),
            role: "developer".into(),
            code: name.to_lowercase(),
            builtin: String::new(),
        }
    }

    #[test]
    fn a_role_note_names_the_order_only_when_there_is_one() {
        let mut row = RoleRow {
            role: "developer",
            label: "Developer",
            chosen: vec![],
            offered: vec![],
        };
        let d = Detail {
            archived: false,
            id: "p1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            description: String::new(),
            lead: None,
            parallel: 2,
            workspaces: vec![],
            agents: vec![agent("a1", "Nova"), agent("a2", "Orion")],
            roles: vec![],
        };
        assert_eq!(
            role_note(&d, &row).as_deref(),
            Some("any agent with this role")
        );
        row.chosen = vec![("r1".into(), "a2".into())];
        assert_eq!(role_note(&d, &row), None);
        row.chosen.push(("r2".into(), "a1".into()));
        assert_eq!(
            role_note(&d, &row).as_deref(),
            Some("tried in this order: Orion, Nova")
        );
    }
}
