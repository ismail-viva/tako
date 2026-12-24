//! An agent's sessions on one piece of work, as tabs: when its session was closed and a new one
//! made, or its conversation was cleared (`/clear`, `/new`), takod keeps the earlier session and
//! numbers the next. The current one, the one that isn't closed, carries a dot in its status
//! colour. A pane shows them over its terminal or its page.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, FontWeight, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use tako_proto::transcript::SessionInfo;

use crate::app::TakoApp;
use crate::components::badge::status_label;
use crate::components::hsla;
use crate::components::tooltip::Tooltip;
use crate::refs::with_app;
use crate::store::WorkRows;
use crate::terminal::sessions::live;

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn made(v: &Value) -> (i64, u64) {
    (
        v.get("created_at").and_then(Value::as_i64).unwrap_or(0),
        v.get("seq").and_then(Value::as_u64).unwrap_or(0),
    )
}

fn info(v: &Value) -> SessionInfo {
    SessionInfo {
        id: text(v, "id").to_owned(),
        handle: text(v, "handle").to_owned(),
        seq: u32::try_from(made(v).1).unwrap_or(0),
        status: text(v, "status").to_owned(),
    }
}

/// Whether `s` is the one its agent works in now; the others of its handle are closed.
#[must_use]
pub(crate) fn current(s: &SessionInfo) -> bool {
    s.status != "closed"
}

/// Every session that had `handle`, oldest first.
#[must_use]
pub(crate) fn lineage(work: Option<&WorkRows>, handle: &str) -> Vec<SessionInfo> {
    let mut rows: Vec<&Value> = work
        .map(|w| w.sessions.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|s| text(s, "handle") == handle)
        .collect();
    rows.sort_by_key(|s| made(s));
    rows.into_iter().map(info).collect()
}

/// The session to open for the agent with this id: of `handle` or on `task` (a key) when given,
/// a running one first, then an open one, then the newest.
#[must_use]
pub(crate) fn agent_session(
    work: &WorkRows,
    agent: &str,
    handle: Option<&str>,
    task: Option<&str>,
) -> Option<SessionInfo> {
    let task_id = match task {
        Some(key) => Some(
            work.tasks
                .iter()
                .find(|t| text(t, "key") == key)
                .map(|t| text(t, "id"))?,
        ),
        None => None,
    };
    work.sessions
        .iter()
        .filter(|s| match handle {
            Some(h) => text(s, "handle") == h,
            None => text(s, "agent_id") == agent,
        })
        .filter(|s| task_id.is_none_or(|t| text(s, "task_id") == t))
        .max_by_key(|s| {
            let status = text(s, "status");
            (live(status), status != "closed", made(s))
        })
        .map(info)
}

/// The sessions to read on the task `key`, id and handle: each of its agents' current one, else
/// its newest, in the order the agents started.
#[must_use]
pub(crate) fn of_task(work: &WorkRows, key: &str) -> Vec<(String, String)> {
    let task = work.tasks.iter().find(|t| text(t, "key") == key);
    let Some(task) = task.map(|t| text(t, "id")) else {
        return Vec::new();
    };
    let mut rows: Vec<&Value> = work
        .sessions
        .iter()
        .filter(|s| text(s, "task_id") == task)
        .collect();
    rows.sort_by_key(|s| made(s));
    let mut handles: Vec<&str> = Vec::new();
    for h in rows.iter().map(|s| text(s, "handle")) {
        if !handles.contains(&h) {
            handles.push(h);
        }
    }
    handles
        .into_iter()
        .filter_map(|h| {
            let all = lineage(Some(work), h);
            let s = all.get(newest(&all))?;
            Some((s.id.clone(), s.handle.clone()))
        })
        .collect()
}

/// The index of the session to show first: the newest current one, else the newest.
#[must_use]
pub(crate) fn newest(sessions: &[SessionInfo]) -> usize {
    sessions
        .iter()
        .rposition(current)
        .unwrap_or_else(|| sessions.len().saturating_sub(1))
}

impl TakoApp {
    /// The tabs of `sessions`, with `on` shown; none when there is nothing to switch between.
    /// `place` tells this strip from others on screen, and a click hands the session to `pick`.
    pub(crate) fn session_tabs(
        &self,
        place: &str,
        sessions: &[SessionInfo],
        on: &str,
        pick: impl Fn(&mut Self, &SessionInfo, &mut Context<Self>) + Clone + 'static,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        if sessions.len() < 2 {
            return None;
        }
        let t = &self.theme;
        let c = &t.c;
        let tabs = sessions.iter().enumerate().map(|(i, s)| {
            let shown = s.id == on;
            let id = SharedString::from(format!("{place}-tab-{}", s.id));
            let selector = id.clone();
            let (pick, session) = (pick.clone(), s.clone());
            let tip = if current(s) {
                format!("Current session · {}", status_label(&s.status))
            } else {
                "Earlier session · read what it did".to_owned()
            };
            div()
                .id(id)
                .debug_selector(move || selector.to_string())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(22.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_size(px(11.5))
                .text_color(hsla(if shown { c.fg } else { c.fg2 }))
                .when(shown, |d| {
                    d.bg(hsla(c.content))
                        .shadow_sm()
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!shown, |d| d.hover(|h| h.bg(hsla(c.hover))))
                .tooltip(Tooltip::text(t, tip))
                .on_click(with_app(move |app, _, cx| pick(app, &session, cx)))
                .when(current(s), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .size(px(7.0))
                            .rounded_full()
                            .bg(hsla(t.status_color(&s.status))),
                    )
                })
                // Not `seq`: takod counts sessions without an assignment across the project.
                .child(format!("Session {}", i + 1))
        });
        Some(
            div()
                .id(SharedString::from(format!("{place}-tabs")))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.0))
                .p(px(3.0))
                .overflow_x_scroll()
                .bg(hsla(c.raised2))
                .children(tabs),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn work() -> WorkRows {
        let row = |id: &str, agent: &str, task: &str, seq: u32, status: &str, at: i64| {
            json!({"id": id, "agent_id": agent, "task_id": task, "seq": seq, "status": status,
                   "handle": format!("{agent}@{task}"), "created_at": at})
        };
        WorkRows {
            sessions: vec![
                row("s3", "nova", "T1", 3, "running", 30),
                row("s1", "nova", "T1", 1, "closed", 10),
                row("s2", "nova", "T1", 2, "closed", 20),
                row("s4", "nova", "T2", 1, "completed", 40),
                row("s5", "vega", "T2", 1, "closed", 50),
            ],
            tasks: vec![
                json!({"id": "T1", "key": "SHOP-1"}),
                json!({"id": "T2", "key": "SHOP-2"}),
            ],
        }
    }

    #[test]
    fn a_handles_sessions_come_oldest_first_with_one_current() {
        let all = lineage(Some(&work()), "nova@T1");
        let ids: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["s1", "s2", "s3"]);
        assert_eq!(all.iter().filter(|s| current(s)).count(), 1);
        assert_eq!(newest(&all), 2);
        assert_eq!(newest(&all[..2]), 1, "all closed: the newest");
        assert!(lineage(None, "nova@T1").is_empty());
    }

    #[test]
    fn a_tasks_agents_are_read_at_their_newest_session() {
        let ids = |key| {
            let all = of_task(&work(), key);
            all.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        assert_eq!(ids("SHOP-1"), ["s3"]);
        assert_eq!(ids("SHOP-2"), ["s4", "s5"]);
        assert!(ids("SHOP-9").is_empty());
    }

    #[test]
    fn an_agent_opens_in_its_running_session_then_its_newest() {
        let w = work();
        let id = |agent, handle, task| agent_session(&w, agent, handle, task).map(|s| s.id);
        assert_eq!(id("nova", None, None).as_deref(), Some("s3"), "running");
        assert_eq!(id("nova", None, Some("SHOP-2")).as_deref(), Some("s4"));
        assert_eq!(id("vega", None, None).as_deref(), Some("s5"), "closed");
        assert_eq!(id("", Some("nova@T1"), None).as_deref(), Some("s3"));
        assert_eq!(id("vega", None, Some("SHOP-1")), None);
        assert_eq!(id("vega", None, Some("SHOP-9")), None);
    }
}
