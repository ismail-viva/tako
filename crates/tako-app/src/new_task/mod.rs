//! The New task overlay (⌘N or Space n, from anywhere): the goal, then project, workspaces,
//! priority and dependencies. ⌘⏎ sends it to takod's
//! `task.create`, the call `tako task new` makes, so the task goes through intake the same way.
//!
//! Keys stay in the overlay while it's open: typing fills the goal or the dependency field,
//! Tab and Shift-Tab move between fields, ← and → (or h and l) change a choice, Space toggles a
//! workspace, 0 to 4 set the priority and a leaves it to the writer, Esc closes.

pub(crate) mod model;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, Keystroke, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use self::model::{Field, NewTaskForm};
pub(crate) use self::model::{MODES, mode_note};
use crate::app::TakoApp;
use crate::components::badge::{StatusBadge, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::segmented::Segmented;
use crate::components::{hsla, wash};
use crate::connection::Request;
use crate::selection::SelectText as _;
use crate::shell::actions::key;
use crate::store::Link;
use crate::theme::Theme;

impl TakoApp {
    /// Opens the overlay on the project on show (does nothing while it's open).
    pub(crate) fn open_new_task(&mut self, cx: &mut Context<Self>) {
        if self.new_task.is_some() {
            return;
        }
        self.palette = None;
        self.leader = None;
        self.switcher_open = false;
        let current = self.current_project().map(|p| p.id.clone());
        self.new_task = Some(NewTaskForm::new(
            self.store.projects.clone(),
            current.as_deref(),
        ));
        cx.notify();
    }

    /// Closes the overlay unless it's waiting for takod.
    pub(crate) fn close_new_task(&mut self, cx: &mut Context<Self>) {
        if self.new_task.as_ref().is_some_and(|f| !f.submitting) {
            self.new_task = None;
            cx.notify();
        }
    }

    /// The task keys the dependency field accepts: those the app knows of.
    fn known_task_keys(&self) -> Vec<String> {
        self.store
            .finder
            .tasks
            .iter()
            .filter_map(|t| t.label.split_whitespace().next())
            .map(str::to_uppercase)
            .collect()
    }

    /// Validates the form and sends it to takod.
    pub(crate) fn submit_new_task(&mut self, cx: &mut Context<Self>) {
        let known = self.known_task_keys();
        let live = matches!(self.store.link, Link::Live { .. });
        let Some(form) = self.new_task.as_mut() else {
            return;
        };
        if form.submitting {
            return;
        }
        match form.validate(&known) {
            Err(e) => {
                form.focus = e.field;
                form.error = Some(e);
            }
            Ok(params) => {
                let sent = live
                    && self
                        .control
                        .as_ref()
                        .is_some_and(|c| c.send(Request::CreateTask(params)));
                if sent {
                    form.submitting = true;
                    form.error = None;
                } else {
                    form.error = Some(model::Invalid {
                        field: form.focus,
                        message: "takod isn't connected; try again once it is.".into(),
                    });
                }
            }
        }
        cx.notify();
    }

    /// takod's answer to the form: closes it with a toast, or shows why it was refused.
    pub(crate) fn task_created(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        let Some(form) = self.new_task.as_mut() else {
            return;
        };
        form.submitting = false;
        match result {
            Ok(key) => {
                self.new_task = None;
                self.toast(
                    format!("{key} created · it waits in your Inbox once it is written"),
                    cx,
                );
            }
            Err(message) => {
                form.error = Some(model::Invalid {
                    field: form.focus,
                    message,
                });
            }
        }
        cx.notify();
    }

    /// A keystroke while the overlay is open; true when it was used (nearly all are, so the
    /// screen behind doesn't react).
    pub(crate) fn new_task_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let command = m.platform || m.control;
        let k = ks.key.as_str();
        if command && k == "enter" {
            self.submit_new_task(cx);
            return true;
        }
        if k == "escape" {
            self.close_new_task(cx);
            return true;
        }
        let Some(form) = self.new_task.as_mut() else {
            return false;
        };
        if !form.submitting && crate::keys::form_clipboard(form, ks, cx) {
            cx.notify();
            return true;
        }
        // The caret's keys come before the shortcuts: Ctrl+Left is a word back, not a command.
        if !form.submitting && form.edit_key(ks) {
            cx.notify();
            return true;
        }
        if crate::keys::typed(ks).is_none() && (command || m.alt) {
            // Quit and close-window go on to their bindings; other shortcuts wait.
            return matches!(k, "q" | "w");
        }
        if form.submitting {
            return true;
        }
        let typed = crate::keys::typed(ks);
        match (k, form.focus) {
            ("tab", _) => form.tab(m.shift),
            ("enter", Field::Goal) => form.type_text("\n"),
            ("space" | "enter", Field::Workspaces) => form.toggle_workspace(),
            ("left" | "h", f) if !f.takes_text() => form.step(-1),
            ("right" | "l", f) if !f.takes_text() => form.step(1),
            (_, Field::Priority) if typed.is_some_and(|c| ("0"..="4").contains(&c)) => {
                form.priority = typed.and_then(|c| c.parse().ok());
            }
            ("a", Field::Priority) => form.priority = None,
            ("space", f) if f.takes_text() => form.type_text(" "),
            (_, f) if f.takes_text() => {
                if let Some(c) = typed {
                    form.type_text(c);
                }
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// The focused text field's caret, and a click that moves it.
    fn new_task_editing(&self, form: &NewTaskForm, cx: &mut Context<Self>) -> Editing {
        Editing::of(
            form.caret,
            Some(cx.entity().downgrade()),
            |app, at, extend| {
                if let Some(f) = app.new_task.as_mut() {
                    f.place(at, extend);
                }
            },
        )
    }

    /// The overlay, while open.
    pub(crate) fn new_task_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.new_task.as_ref()?;
        let t = &self.theme;
        let this = cx.entity().downgrade();
        let edit = move |f: Box<dyn Fn(&mut NewTaskForm)>| {
            let this = this.clone();
            move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                let _gone = this.update(cx, |app, cx| {
                    if let Some(form) = app.new_task.as_mut()
                        && !form.submitting
                    {
                        f(form);
                        cx.notify();
                    }
                });
            }
        };
        let mut controls: Vec<(Field, AnyElement)> = Vec::new();
        for field in form.fields() {
            let control: AnyElement = match field {
                Field::Goal => continue,
                Field::Project => chips(
                    t,
                    form.projects.iter().enumerate().map(|(i, p)| {
                        let pick = edit(Box::new(move |f: &mut NewTaskForm| f.pick_project(i)));
                        (p.name.clone().into(), i == form.project, false, pick)
                    }),
                ),
                Field::Workspaces => {
                    let auto = std::iter::once({
                        let pick = edit(Box::new(|f: &mut NewTaskForm| {
                            f.ws_cursor = 0;
                            f.toggle_workspace();
                        }));
                        (
                            SharedString::from("Let the Writer choose"),
                            form.workspaces.is_empty(),
                            form.focus == field && form.ws_cursor == 0,
                            pick,
                        )
                    });
                    let picks = form.workspace_picks().iter().enumerate().map(|(i, w)| {
                        let pick = edit(Box::new(move |f: &mut NewTaskForm| {
                            f.ws_cursor = i + 1;
                            f.toggle_workspace();
                        }));
                        (
                            format!("{} · {}", w.code, w.name).into(),
                            form.workspaces.contains(&w.code),
                            form.focus == field && form.ws_cursor == i + 1,
                            pick,
                        )
                    });
                    chips(t, auto.chain(picks))
                }
                Field::Mode => {
                    let this = cx.entity().downgrade();
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            Segmented::new(
                                t,
                                "new-task-mode",
                                MODES.map(|(_, label)| label),
                                usize::from(form.ask),
                            )
                            .on_select(move |i, _, cx| {
                                let _gone = this.update(cx, |app, cx| {
                                    if let Some(f) = app.new_task.as_mut() {
                                        f.ask = i == 1;
                                        cx.notify();
                                    }
                                });
                            }),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(hsla(t.c.fg2))
                                .child(mode_note(form.ask)),
                        )
                        .into_any_element()
                }
                Field::Priority => {
                    let this = cx.entity().downgrade();
                    Segmented::new(
                        t,
                        "new-task-priority",
                        ["Auto", "P0", "P1", "P2", "P3", "P4"],
                        form.priority.map_or(0, |p| usize::from(p) + 1),
                    )
                    .on_select(move |i, _, cx| {
                        let _gone = this.update(cx, |app, cx| {
                            if let Some(f) = app.new_task.as_mut() {
                                f.priority = i.checked_sub(1).and_then(|p| p.try_into().ok());
                                cx.notify();
                            }
                        });
                    })
                    .into_any_element()
                }
                Field::Profile => {
                    let this = cx.entity().downgrade();
                    let at = form
                        .profile
                        .and_then(|p| model::PROFILES.iter().position(|(code, _)| *code == p))
                        .map_or(0, |i| i + 1);
                    Segmented::new(
                        t,
                        "new-task-profile",
                        ["Project's", "Economy", "Balanced", "Performance"],
                        at,
                    )
                    .on_select(move |i, _, cx| {
                        let _gone = this.update(cx, |app, cx| {
                            if let Some(f) = app.new_task.as_mut() {
                                f.profile = i
                                    .checked_sub(1)
                                    .and_then(|i| model::PROFILES.get(i))
                                    .map(|(code, _)| *code);
                                cx.notify();
                            }
                        });
                    })
                    .into_any_element()
                }
                Field::DependsOn => text_box_at(
                    t,
                    &form.depends_on,
                    "None · type task keys, like SHOP-12",
                    form.focus == field,
                    false,
                    Some(self.new_task_editing(form, cx)),
                ),
            };
            controls.push((field, control));
        }
        let error = form.error.as_ref().map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(t.c.red))
                .child(format!("{}: {}", e.field.label(), e.message))
        });
        let this = cx.entity().downgrade();
        let cancel = {
            let this = this.clone();
            move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                let _gone = this.update(cx, |app, cx| app.close_new_task(cx));
            }
        };
        let create = move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
            let _gone = this.update(cx, |app, cx| app.submit_new_task(cx));
        };
        let mut take = |f: Field| {
            controls
                .iter()
                .position(|(g, _)| *g == f)
                .map(|i| controls.remove(i).1)
                .unwrap_or_else(|| div().into_any_element())
        };
        let on = |f: Field| form.focus == f;
        let pkey = form.project().map_or("NEW".to_owned(), |p| p.key.clone());
        let buttons = div()
            .flex()
            .flex_row()
            .flex_none()
            .gap(px(8.0))
            .child(
                Button::new(t, "new-task-cancel", "Cancel")
                    .kind(ButtonKind::Secondary)
                    .shortcut("esc")
                    .on_click(cancel),
            )
            .child(
                Button::new(
                    t,
                    "new-task-create",
                    if form.submitting {
                        "Creating…"
                    } else {
                        "Create task"
                    },
                )
                .kind(ButtonKind::Primary)
                .icon(path::PLUS)
                .disabled(form.submitting)
                .shortcut(key("⌘⏎", "⌃⏎"))
                .on_click(create),
            );
        let pill = |text: SharedString, col: Rgba| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(20.0))
                .px(px(8.0))
                .rounded(px(10.0))
                .bg(wash(col, 0.15))
                .text_color(hsla(col))
                .text_size(px(t.sizes.small))
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        let pills = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg2))
                    .child(format!("{pkey}-new")),
            )
            .child(StatusBadge::new(t, "inbox"))
            .child(pill(
                form.priority
                    .map_or("Auto priority".into(), |p| format!("P{p}").into()),
                t.c.gray,
            ))
            .children(
                form.profile
                    .map(|p| pill(status_label(p).into(), t.c.accent)),
            );
        let header = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(380.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(pills)
                    .child(
                        div()
                            .mt(px(2.0))
                            .text_size(px(22.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg3))
                            .child("New task"),
                    )
                    .child(div().mt(px(4.0)).child(take(Field::Project))),
            )
            .child(buttons);
        let goal = card(t)
            .child(sect(t, path::GOAL, "Task", on(Field::Goal)))
            .child(text_box_at(
                t,
                &form.goal,
                "Say it in your own words. For example: Add CSV export to the reports page",
                on(Field::Goal),
                true,
                Some(self.new_task_editing(form, cx)),
            ))
            .child(sect(t, path::SPARKLES, "How to write it", on(Field::Mode)))
            .child(take(Field::Mode));
        let main = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .pt(px(22.0))
            .px(px(26.0))
            .pb(px(30.0))
            .child(header)
            .children(error)
            .child(goal)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg2))
                    .child("Next: you approve it in the Inbox, its workflow runs, then delivery"),
            );
        let field = |f: Field, glyph, title: &'static str, body: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(sect(t, glyph, title, on(f)))
                .child(body)
        };
        let side = div()
            .id("new-task-side")
            .w(px(320.0))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(hsla(t.c.line))
            .bg(t.glass.pane(t.c.win))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(20.0))
                    .px(px(18.0))
                    .py(px(20.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg3))
                            .child("Task details"),
                    )
                    .child(field(
                        Field::Workspaces,
                        path::FOLDER_OPEN,
                        "Workspaces",
                        take(Field::Workspaces),
                    ))
                    .child(field(
                        Field::Priority,
                        path::GOAL,
                        "Priority",
                        take(Field::Priority),
                    ))
                    .child(field(
                        Field::Profile,
                        path::RULES,
                        "Profile",
                        take(Field::Profile),
                    ))
                    .child(field(
                        Field::DependsOn,
                        path::DOC,
                        "Depends on",
                        take(Field::DependsOn),
                    ))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg3))
                            .child("Agents and notes appear after it's created."),
                    ),
            );
        Some(
            div()
                .size_full()
                .flex()
                .flex_row()
                .child(
                    div()
                        .id("new-task")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .child(main),
                )
                .child(side)
                .into_any_element(),
        )
    }
}

fn card(t: &Arc<Theme>) -> crate::components::card::Card {
    crate::components::card::Card::new(t).grow()
}

/// A detail-style heading; the focused field's is in the accent colour.
fn sect(
    t: &Theme,
    glyph: crate::components::icon::Glyph,
    title: &'static str,
    focused: bool,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(if focused { t.c.accent_fg } else { t.c.fg2 }))
        .child(Icon::new(glyph, if focused { t.c.accent_fg } else { t.c.fg3 }).size(14.0))
        .child(title)
}

type OnPick = Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

/// Chips: (label, chosen, highlighted by the keys, on click).
pub(crate) fn chips(
    t: &Arc<Theme>,
    items: impl Iterator<
        Item = (
            SharedString,
            bool,
            bool,
            impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
        ),
    >,
) -> AnyElement {
    let c = &t.c;
    let mut out = div().flex().flex_row().flex_wrap().gap(px(6.0));
    for (i, (label, on, cursor, pick)) in items.enumerate() {
        let pick: OnPick = Box::new(pick);
        out = out.child(
            div()
                .id(i)
                .debug_selector(|| format!("chip-{label}"))
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(hsla(if cursor {
                    c.accent
                } else if on {
                    c.accent_ring
                } else {
                    c.line2
                }))
                .bg(hsla(if on { c.accent_soft } else { c.raised2 }))
                .text_size(px(12.0))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .when(!on, |d| {
                    d.hover(|s| s.bg(hsla(c.hover)).text_color(hsla(c.fg)))
                })
                .cursor_pointer()
                .on_click(pick)
                .child(label),
        );
    }
    out.into_any_element()
}

/// A text box drawn from `text` (the overlay takes the keys itself): a caret at the end while
/// `focused`, the placeholder while empty, several lines when `multi`.
pub(crate) fn text_box(
    t: &Arc<Theme>,
    text: &str,
    placeholder: &'static str,
    focused: bool,
    multi: bool,
) -> AnyElement {
    text_box_at(t, text, placeholder, focused, multi, None)
}

/// The text of a focused box with its caret where it is and its selection marked. The text is
/// laid out once, wrapped, and the caret is drawn where that layout puts its byte.
pub(crate) fn edited_text(t: &Theme, text: &str, edit: Editing) -> AnyElement {
    let c = &t.c;
    let Editing { caret, place } = edit;
    let at = caret.at(text);
    let marked = caret.selection(text).map(|range| {
        let style = gpui::HighlightStyle {
            background_color: Some(hsla(c.accent).opacity(0.3)),
            ..Default::default()
        };
        (range, style)
    });
    // A last line that is empty has no glyph to stand the caret on; a space gives it one.
    let shown = if text.ends_with('\n') {
        format!("{text} ")
    } else {
        text.to_owned()
    };
    let styled = gpui::StyledText::new(shown).with_highlights(marked);
    let layout = styled.layout().clone();
    let clicked = layout.clone();
    let colour = hsla(c.accent_fg);
    let mark = gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            if let Some(origin) = layout.position_for_index(at) {
                let size = gpui::size(px(1.5), layout.line_height());
                window.paint_quad(gpui::fill(gpui::Bounds { origin, size }, colour));
            }
        },
    )
    .absolute()
    .size_full();
    // GPUI's own `child`: this text is edited, not selected with the mouse.
    let field = div()
        .relative()
        .w_full()
        .min_h(px(20.0))
        .cursor_text()
        .on_mouse_down(gpui::MouseButton::Left, move |e, _, cx| {
            // The nearest character when the click is beside the text.
            let (Ok(at) | Err(at)) = clicked.index_for_position(e.position);
            place(at, e.modifiers.shift, cx);
        });
    let body = gpui::ParentElement::child(field, styled);
    gpui::ParentElement::child(body, mark).into_any_element()
}

/// What a click in a field's text does: the byte clicked, and whether Shift was down.
pub(crate) type Place = std::rc::Rc<dyn Fn(usize, bool, &mut gpui::App)>;

/// A field's caret, and what a click in its text does with the byte clicked (and Shift).
pub(crate) struct Editing {
    pub(crate) caret: crate::textedit::Caret,
    pub(crate) place: Place,
}

impl Editing {
    /// `caret`, with a click handed to `place` on the app `this` (the byte clicked, and Shift).
    pub(crate) fn of(
        caret: crate::textedit::Caret,
        this: Option<gpui::WeakEntity<TakoApp>>,
        place: fn(&mut TakoApp, usize, bool),
    ) -> Self {
        Self {
            caret,
            place: std::rc::Rc::new(move |at, extend, cx| {
                let Some(this) = &this else {
                    return;
                };
                let _gone = this.update(cx, |app, cx| {
                    place(app, at, extend);
                    cx.notify();
                });
            }),
        }
    }
}

/// [`text_box`] with the caret and selection of a field that has them (`None`: at the end).
pub(crate) fn text_box_at(
    t: &Arc<Theme>,
    text: &str,
    placeholder: &'static str,
    focused: bool,
    multi: bool,
    edit: Option<Editing>,
) -> AnyElement {
    let c = &t.c;
    let caret = || div().w(px(1.5)).h(px(15.0)).bg(hsla(c.accent_fg));
    let mut body = div().flex().flex_col().w_full();
    if text.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .when(focused, |d| d.child(caret()))
                .child(div().text_color(hsla(c.fg3)).child(placeholder)),
        );
    } else if let Some(edit) = edit.filter(|_| focused) {
        body = gpui::ParentElement::child(body, edited_text(t, text, edit));
    } else {
        let lines: Vec<&str> = text.split('\n').collect();
        let last = lines.len() - 1;
        for (i, line) in lines.into_iter().enumerate() {
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .min_h(px(20.0))
                    .min_w_0()
                    // Long lines wrap inside the box instead of running past it.
                    .child(div().min_w_0().flex_shrink(1.0).child(line.to_owned()))
                    .when(focused && i == last, |d| d.child(caret())),
            );
        }
    }
    div()
        .w_full()
        .when(multi, |d| d.min_h(px(96.0)).text_size(px(14.0)))
        .px(px(12.0))
        .py(px(if multi { 10.0 } else { 5.0 }))
        .rounded(px(t.radii.input))
        .bg(hsla(c.content))
        .border_1()
        .border_color(hsla(if focused { c.accent_ring } else { c.line2 }))
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;
    use tako_proto::setup::TaskCreateParams;

    use super::*;
    use crate::connection::Control;
    use crate::keys::bindings::platform_keys;
    use crate::store::{Finder, Found, Pick, ProjectInfo, Update};

    fn shop() -> ProjectInfo {
        ProjectInfo {
            id: "p1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            workspaces: 2,
            workspace_picks: vec![
                Pick {
                    code: "be".into(),
                    name: "Backend".into(),
                },
                Pick {
                    code: "fe".into(),
                    name: "Frontend".into(),
                },
            ],
        }
    }

    /// Space n (the default preset; ⌘N in the mac one) opens the overlay; the keys fill it in; ⌘⏎ sends `task.create` with
    /// every field, and takod's answer closes it with a toast. A refusal keeps it open.
    #[gpui::test]
    fn the_overlay_sends_the_task_to_intake(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (control, mut asked) = Control::for_test();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.control = Some(control);
            app
        });
        tx.unbounded_send(Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: tako_proto::setup::Counts::default(),
        })
        .unwrap();
        tx.unbounded_send(Update::Projects(vec![shop()])).unwrap();
        tx.unbounded_send(Update::Finder(Finder {
            tasks: vec![Found {
                label: "SHOP-42 Add CSV export".into(),
                hint: "Done".into(),
                ..Found::default()
            }],
            ..Finder::default()
        }))
        .unwrap();
        cx.run_until_parked();

        cx.simulate_keystrokes("space n");
        view.read_with(cx, |app, _| assert!(app.new_task.is_some()));
        // An empty goal is refused and named.
        cx.simulate_keystrokes(&platform_keys("cmd-enter"));
        view.read_with(cx, |app, _| {
            let form = app.new_task.as_ref().unwrap();
            assert_eq!(form.error.as_ref().map(|e| e.field), Some(Field::Goal));
        });
        // Goal, then the backend workspace, P1 and a dependency. The goal is typed out of
        // order and put right with the caret's keys: Home, a word deleted, typing over a
        // selection.
        cx.simulate_keystrokes("C S V space n o w home E x p o r t space end");
        cx.simulate_keystrokes("shift-left shift-left shift-left backspace backspace");
        view.read_with(cx, |app, _| {
            assert_eq!(app.new_task.as_ref().unwrap().goal, "Export CSV");
        });
        cx.simulate_keystrokes("shift-left shift-left shift-left X Y Z left left left");
        cx.simulate_keystrokes("shift-end C S V");
        cx.simulate_keystrokes("tab right tab right space tab 1 tab tab s h o p - 4 2");
        cx.simulate_keystrokes(&platform_keys("cmd-enter"));
        let sent = asked.try_recv().unwrap();
        assert_eq!(
            sent,
            Request::CreateTask(TaskCreateParams {
                project: Some("SHOP".into()),
                goal: "Export CSV".into(),
                mode: Some("goal".into()),
                priority: Some(1),
                workspaces: vec!["be".into()],
                depends_on: vec!["SHOP-42".into()],
                profile: None,
            })
        );
        view.read_with(cx, |app, _| {
            assert!(app.new_task.as_ref().is_some_and(|f| f.submitting));
        });
        // Esc waits while takod is asked; a refusal shows and keeps the form.
        cx.simulate_keystrokes("escape");
        tx.unbounded_send(Update::TaskCreated(Err("no such task".into())))
            .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            let form = app.new_task.as_ref().unwrap();
            assert!(!form.submitting);
            assert_eq!(
                form.error.as_ref().map(|e| e.message.as_str()),
                Some("no such task")
            );
        });
        cx.simulate_keystrokes(&platform_keys("cmd-enter"));
        assert!(asked.try_recv().is_ok());
        tx.unbounded_send(Update::TaskCreated(Ok("SHOP-43".into())))
            .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert!(app.new_task.is_none());
            assert!(
                app.toast
                    .as_deref()
                    .is_some_and(|t| t.starts_with("SHOP-43 created"))
            );
        });
        // Esc closes an open form without sending.
        cx.simulate_keystrokes("space n");
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |app, _| assert!(app.new_task.is_none()));
        assert!(asked.try_recv().is_err());
    }
}
