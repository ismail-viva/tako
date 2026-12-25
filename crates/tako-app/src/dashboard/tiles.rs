//! The Dashboard's four tiles: what needs you, the tasks running, those done this week and
//! today's tokens, each a number with a small picture of it.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::lists::need_icon;
use super::model::{Model, State, span};
use super::work::Work;
use super::{count, title};
use crate::app::TakoApp;
use crate::components::icon::{Icon, path};
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::refs::with_app;
use crate::shell::nav::Destination;
use crate::theme::Theme;
use crate::usage::card;
use crate::usage::model::tokens;

/// How tall a tile's picture is.
const PICTURE_H: f32 = 22.0;
/// The most slots drawn one by one.
const SLOTS_DRAWN: u32 = 12;

/// The four tiles, in two pairs so that they stand four or two in a row.
pub(super) fn tiles(app: &TakoApp, m: &Model, work: Option<&Work>) -> AnyElement {
    let t = &app.theme;
    let pair = |a: AnyElement, b: AnyElement| {
        div()
            .flex_1()
            .min_w(px(340.0))
            .flex()
            .flex_row()
            .gap(px(12.0))
            .child(a)
            .child(b)
    };
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(12.0))
        .child(pair(needs(t, m), running(t, m)))
        .child(pair(done(t, m, work), today(t, work)))
        .into_any_element()
}

fn tile(t: &Theme) -> gpui::Div {
    card(t).flex_1().min_w_0().p(px(14.0)).gap(px(6.0))
}

fn number(n: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(28.0))
        .line_height(px(34.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(n.into())
}

fn picture() -> gpui::Div {
    div().flex().flex_row().h(px(PICTURE_H)).flex_none()
}

fn note(c: gpui::Rgba, s: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(11.5))
        .line_height(px(16.0))
        .text_color(hsla(c))
        .truncate()
        .child(s.into())
}

fn needs(t: &Arc<Theme>, m: &Model) -> AnyElement {
    let n = m.needs.len();
    let mut kinds: Vec<(&str, &str, &'static str, usize)> = Vec::new();
    for r in &m.needs {
        match kinds.iter_mut().find(|k| k.2 == r.kind_label) {
            Some(k) => k.3 += 1,
            None => kinds.push((&r.approval_type, r.status, r.kind_label, 1)),
        }
    }
    let chips = kinds.into_iter().take(5).map(|(kind, status, label, n)| {
        let c = t.status_color(status);
        div()
            .id(SharedString::from(format!("dash-kind-{label}")))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(20.0))
            .px(px(6.0))
            .rounded(px(5.0))
            .bg(wash(c, 0.14))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .tooltip(Tooltip::text(t, format!("{label}: {n}")))
            .child(Icon::new(need_icon(kind, status), c).size(13.0))
            .child(n.to_string())
    });
    tile(t)
        .id("dash-tile-needs")
        .cursor_pointer()
        .when(n > 0, |d| {
            d.bg(wash(t.c.orange, 0.08))
                .border_color(wash(t.c.orange, 0.34))
        })
        .hover(|d| d.border_color(hsla(t.c.line2)))
        .tooltip(Tooltip::text(t, "Open Needs you"))
        .on_click(with_app(|app: &mut TakoApp, _: &ClickEvent, cx| {
            app.go(Destination::NeedsYou, cx);
        }))
        .child(title(t, path::INBOX, t.c.orange, "Needs you"))
        .child(number(n.to_string()).when(n > 0, |d| d.text_color(hsla(t.c.orange))))
        .child(
            picture()
                .items_center()
                .gap(px(4.0))
                .overflow_hidden()
                .children(chips)
                .when(n == 0, |d| {
                    d.child(Icon::new(path::CHECK, t.c.green).size(16.0))
                }),
        )
        .child(match m.needs.first() {
            Some(first) => note(t.c.fg2, format!("Longest wait {}", first.age)),
            None => note(t.c.fg3, "Nothing is waiting on you"),
        })
        .into_any_element()
}

fn running(t: &Arc<Theme>, m: &Model) -> AnyElement {
    let (used, max) = m.slots;
    let (busy, held) = (
        m.agents
            .iter()
            .filter(|a| a.state == State::Working)
            .count(),
        m.agents
            .iter()
            .filter(|a| a.state == State::Waiting)
            .count(),
    );
    let blue = hsla(t.c.blue);
    let rest = hsla(t.c.line2);
    let meter = if max > SLOTS_DRAWN {
        #[allow(clippy::cast_precision_loss)]
        let part = (used as f32 / max as f32).clamp(0.0, 1.0);
        vec![
            div()
                .flex_1()
                .h(px(8.0))
                .rounded(px(3.0))
                .overflow_hidden()
                .bg(rest)
                .child(div().h_full().w(gpui::relative(part)).bg(blue)),
        ]
    } else {
        (0..max)
            .map(|i| {
                div()
                    .flex_1()
                    .h(px(8.0))
                    .rounded(px(3.0))
                    .bg(if i < used { blue } else { rest })
            })
            .collect()
    };
    let agents = match (busy, held) {
        (0, 0) => "No agent is working".to_owned(),
        (_, 0) => format!("{} working", count(busy, "agent")),
        _ => format!("{} working, {held} held up", count(busy, "agent")),
    };
    tile(t)
        .child(title(t, path::PLAY, t.c.blue, "Tasks running"))
        .child(
            div()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(7.0))
                .child(number(used.to_string()))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(t.c.fg3))
                        .child(format!("of {}", count(max as usize, "slot"))),
                ),
        )
        .child(picture().items_center().gap(px(3.0)).children(meter))
        .child(note(t.c.fg3, agents))
        .into_any_element()
}

fn done(t: &Arc<Theme>, m: &Model, work: Option<&Work>) -> AnyElement {
    let days: Vec<(String, i64)> = m
        .done_days
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let day = work.map_or("", |w| w.names[i].as_str());
            let tip = if day.is_empty() {
                format!("{n} done")
            } else {
                format!("{day}: {n} done")
            };
            (tip, i64::try_from(*n).unwrap_or(0))
        })
        .collect();
    let usual = match m.usual {
        Some(ms) => format!("Usually {} each", span(ms)),
        None if m.stand.done == 0 => "None finished in 7 days".to_owned(),
        None => "In the last 7 days".to_owned(),
    };
    tile(t)
        .child(title(t, path::CHECK, t.c.green, "Done this week"))
        .child(number(m.stand.done.to_string()))
        .child(bars(t, "done", days, hsla(t.c.green)))
        .child(note(t.c.fg3, usual))
        .into_any_element()
}

fn today(t: &Arc<Theme>, work: Option<&Work>) -> AnyElement {
    let hours = work.map(|w| {
        let last = w.hours.len();
        w.hours
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let tip = match last - 1 - i {
                    0 => format!("This hour: {}", tokens(*n)),
                    1 => format!("The hour before: {}", tokens(*n)),
                    ago => format!("{ago} hours ago: {}", tokens(*n)),
                };
                (tip, *n)
            })
            .collect()
    });
    tile(t)
        .child(title(t, path::USAGE, t.c.accent_fg, "Tokens today"))
        .child(number(
            work.map_or_else(|| "–".to_owned(), |w| tokens(w.today())),
        ))
        .child(bars(
            t,
            "tokens",
            hours.unwrap_or_default(),
            hsla(t.c.accent),
        ))
        .child(note(
            t.c.fg3,
            work.map_or_else(|| "Reading usage…".to_owned(), Work::against_yesterday),
        ))
        .into_any_element()
}

/// Small bars side by side, each with what it stands for as its tooltip; an empty one keeps a
/// line in its place.
fn bars(t: &Arc<Theme>, id: &str, all: Vec<(String, i64)>, c: Hsla) -> impl IntoElement {
    let most = all.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1);
    picture()
        .items_end()
        .gap(px(3.0))
        .children(all.into_iter().enumerate().map(|(i, (tip, n))| {
            #[allow(clippy::cast_precision_loss)]
            let h = (n as f32 / most as f32 * PICTURE_H).max(if n > 0 { 3.0 } else { 2.0 });
            // The tooltip answers over the whole height, not only over the bar.
            div()
                .id(SharedString::from(format!("dash-{id}-{i}")))
                .flex_1()
                .max_w(px(26.0))
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .tooltip(Tooltip::text(t, tip))
                .child(div().h(px(h)).rounded_t(px(2.0)).bg(if n > 0 {
                    c
                } else {
                    hsla(t.c.line2)
                }))
        }))
}
