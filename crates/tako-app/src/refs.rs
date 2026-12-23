//! References: a task, an agent or a session named anywhere in the app. The first click selects
//! one and the second (a double click), or Enter, opens it: a task's detail, an agent's session.
//! A click elsewhere, another key or another screen drops the selection.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use crate::app::TakoApp;
use crate::components::hsla;
use crate::session_tabs::agent_session;
use crate::shell::nav::Destination;
use crate::watch::Target;

/// What a reference names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ref {
    /// A task, by key.
    Task(String),
    /// One session, by id and handle.
    Session {
        /// Its id.
        id: String,
        /// Its handle.
        handle: String,
    },
    /// An agent (its name, code name, id or a session's handle), on a task when the place says
    /// which: the session it works in.
    Agent {
        /// Who.
        who: String,
        /// The task's key.
        task: Option<String>,
    },
}

/// The selected reference: the element that shows it and what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picked {
    id: SharedString,
    to: Ref,
}

/// A handler that runs `f` on the app, the window's root view, for views drawn without a context.
pub(crate) fn with_app<E>(
    f: impl Fn(&mut TakoApp, &E, &mut Context<TakoApp>) + 'static,
) -> impl Fn(&E, &mut Window, &mut gpui::App) + 'static {
    move |e, window, cx| {
        if let Some(Some(app)) = window.root::<TakoApp>() {
            app.update(cx, |app, cx| f(app, e, cx));
        }
    }
}

impl TakoApp {
    /// A box for what shows the reference `to`; `id` tells it from the others on screen.
    pub(crate) fn link(&self, id: impl Into<SharedString>, to: Ref) -> gpui::Stateful<gpui::Div> {
        let c = &self.theme.c;
        let id = id.into();
        let on = self.picked.as_ref().is_some_and(|p| p.id == id);
        let picked = Picked {
            id: id.clone(),
            to: to.clone(),
        };
        let selector = id.clone();
        div()
            .id(id)
            .debug_selector(move || selector.to_string())
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(|s| s.bg(hsla(c.hover)))
            .relative()
            .children(self.parts.mark_link(&picked))
            .children(self.parts.panel.mark(on))
            // Drawn over the edge, not as a border: selecting must not move anything.
            .when(on, |d| {
                d.bg(hsla(c.accent_soft)).child(
                    div()
                        .absolute()
                        .inset(px(-2.0))
                        .rounded(px(7.0))
                        .border(px(1.5))
                        .border_color(hsla(c.accent)),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                with_app(move |app, _, cx| {
                    app.picked = Some(picked.clone());
                    cx.notify();
                }),
            )
            // The first click also reaches the row around it, which selects itself.
            .on_click(with_app(move |app, e: &ClickEvent, cx| {
                if e.click_count() > 1 {
                    cx.stop_propagation();
                    app.open_ref(&to, cx);
                }
            }))
    }

    /// `child` as a reference to the agent `who`, or as it is when `who` is no agent (you, Tako).
    pub(crate) fn agent_link(
        &self,
        id: impl Into<SharedString>,
        who: &str,
        task: Option<&str>,
        child: impl IntoElement,
    ) -> AnyElement {
        if self.agent_row(who).is_none() {
            return child.into_any_element();
        }
        let to = Ref::Agent {
            who: who.to_owned(),
            task: task.map(str::to_owned),
        };
        self.link(id, to).child(child).into_any_element()
    }

    /// Enter with a reference selected opens it; any other key drops the selection.
    pub(crate) fn ref_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.picked.take() else {
            return false;
        };
        cx.notify();
        if ks.key != "enter" || ks.modifiers.modified() {
            return false;
        }
        self.open_ref(&p.to, cx);
        true
    }

    /// Opens what `to` names.
    pub(crate) fn open_ref(&mut self, to: &Ref, cx: &mut Context<Self>) {
        self.picked = None;
        match to {
            Ref::Task(key) => self.open_task_ref(key.clone(), cx),
            Ref::Session { id, handle } => self.open_session(id.clone(), handle.clone(), cx),
            Ref::Agent { who, task } => self.open_agent(who, task.as_deref(), cx),
        }
    }

    /// A task's detail; over Tasks when the Sessions screen names it, since that screen's own
    /// keys belong to its terminals.
    fn open_task_ref(&mut self, key: String, cx: &mut Context<Self>) {
        if self.shell.destination == Destination::Sessions {
            self.drop_watch();
            self.go(Destination::Tasks, cx);
        }
        self.open_detail(key, cx);
    }

    /// A session's terminal, or its transcript once it is closed.
    pub(crate) fn open_session(&mut self, id: String, handle: String, cx: &mut Context<Self>) {
        if self.store.finder.rows.iter().any(|r| r.id == id) {
            self.session_select(&id);
            self.open_terminal(id, handle, cx);
        } else {
            self.open_watch(Target::Session { id, handle }, Vec::new(), cx);
        }
    }

    /// The session `who` works in, on `task` when given, else its newest.
    pub(crate) fn open_agent(&mut self, who: &str, task: Option<&str>, cx: &mut Context<Self>) {
        let (id, name) = self.agent_row(who).map_or_else(
            || (String::new(), who.to_owned()),
            |a| {
                let text = |k: &str| a.get(k).and_then(|v| v.as_str()).unwrap_or_default();
                (text("id").to_owned(), text("name").to_owned())
            },
        );
        let handle = who.contains('@').then_some(who);
        let found = self
            .store
            .work
            .as_deref()
            .and_then(|w| agent_session(w, &id, handle, task));
        match (found, task) {
            (Some(s), _) => self.open_session(s.id, s.handle, cx),
            (None, Some(task)) => self.toast(format!("{name} has no session on {task} yet"), cx),
            (None, None) => self.toast(format!("{name} has no session yet"), cx),
        }
    }
}

#[cfg(test)]
mod tests;
