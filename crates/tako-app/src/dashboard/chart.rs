//! The Dashboard's figures on the right: agent time or tokens on each of the last seven days,
//! and where the project's tasks stand.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::model::Stand;
use super::work::{Work, hours};
use super::{count, title};
use crate::app::TakoApp;
use crate::components::icon::path;
use crate::components::segmented::Segmented;
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, wash};
use crate::refs::with_app;
use crate::theme::Theme;
use crate::usage::model::{Tab, axis_step, measure, tokens};
use crate::usage::{axis, card, parts, time_colors};

/// How tall the plot is.
const PLOT_H: f32 = 138.0;
/// Half a tick's line, so that its number stands level with its gridline.
const HALF_TICK: f32 = 6.0;

/// The last seven days, with the picked day's numbers under them.
pub(super) fn week(app: &TakoApp, work: Option<&Work>) -> AnyElement {
    let t = &app.theme;
    let tab = app.dash.tab();
    let switch = Segmented::new(
        t,
        "dash-measure",
        ["Time", "Tokens"],
        usize::from(tab == Tab::Tokens),
    )
    .on_select(|i, window, cx| {
        with_app(move |app: &mut TakoApp, (): &(), cx| {
            app.dash.by_tokens = i == 1;
            cx.notify();
        })(&(), window, cx);
    });
    let (head, sub) = match (work, app.dash.failed()) {
        (Some(w), _) => w.headline(tab),
        (None, Some(why)) => ("Can't read usage".to_owned(), why.to_owned()),
        (None, None) => ("Reading usage…".to_owned(), " ".to_owned()),
    };
    let empty = Work::default();
    let w = work.unwrap_or(&empty);
    card(t)
        .px(px(14.0))
        .py(px(12.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(title(t, path::ACTIVITY, t.c.fg3, "Last 7 days").flex_1())
                .child(switch),
        )
        .child(
            div()
                .mt(px(10.0))
                .text_size(px(18.0))
                .line_height(px(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(head),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(t.c.fg2))
                .child(sub),
        )
        .child(plot(t, w, tab, app.dash.day))
        .child(reading(t, w, tab, app.dash.day))
        .into_any_element()
}

fn plot(t: &Arc<Theme>, w: &Work, tab: Tab, picked: usize) -> impl IntoElement {
    let max = w.days.iter().map(|d| measure(d, tab)).max().unwrap_or(0);
    let step = axis_step(max, tab);
    let top = step * 3;
    let ticks = (0..4).rev().map(|i| {
        div()
            .h(px(HALF_TICK * 2.0))
            .text_right()
            .whitespace_nowrap()
            .child(axis(tab, step * i))
    });
    let lines = (0..4).map(|i| {
        div()
            .h(px(1.0))
            .w_full()
            .bg(hsla(if i == 3 { t.c.line2 } else { t.c.line }))
    });
    let days = w.days.iter().enumerate().map(|(i, d)| {
        let segs: Vec<(i64, Hsla)> = parts(t, tab, d)
            .into_iter()
            .rev()
            .filter(|(v, _)| *v > 0)
            .collect();
        let bar = div()
            .w_full()
            .max_w(px(26.0))
            .flex()
            .flex_col()
            .gap(px(1.0));
        let bar = segs.into_iter().enumerate().fold(bar, |bar, (at, (v, c))| {
            #[allow(clippy::cast_precision_loss)]
            let h = (v as f32 / top as f32 * PLOT_H).clamp(1.0, PLOT_H);
            bar.child(div().h(px(h)).bg(c).when(at == 0, |d| d.rounded_t(px(3.0))))
        });
        let on = i == picked;
        div()
            .id(SharedString::from(format!("dash-day-{i}")))
            .debug_selector(move || format!("dash-day-{i}"))
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .on_hover(with_app(move |app: &mut TakoApp, over: &bool, cx| {
                if *over {
                    app.dash.day = i;
                    cx.notify();
                }
            }))
            .on_click(with_app(move |app: &mut TakoApp, _: &ClickEvent, cx| {
                app.dash.day = i;
                cx.notify();
            }))
            .child(
                div()
                    .h(px(PLOT_H))
                    .px(px(4.0))
                    .flex()
                    .flex_col()
                    .justify_end()
                    .items_center()
                    .rounded_t(px(4.0))
                    .overflow_hidden()
                    .when(on, |d| d.bg(hsla(t.c.hover)))
                    .child(bar),
            )
            .child(
                div()
                    .pt(px(5.0))
                    .text_center()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(hsla(if on { t.c.fg } else { t.c.fg3 }))
                    .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(w.names[i].clone()),
            )
    });
    div()
        .mt(px(12.0))
        .flex()
        .flex_row()
        .gap(px(8.0))
        .child(
            div()
                .w(px(34.0))
                .h(px(PLOT_H + 2.0 * HALF_TICK))
                .flex_none()
                .flex()
                .flex_col()
                .justify_between()
                .text_size(px(10.5))
                .line_height(px(HALF_TICK * 2.0))
                .text_color(hsla(t.c.fg3))
                .children(ticks),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .pt(px(HALF_TICK))
                .child(
                    div()
                        .absolute()
                        .top(px(HALF_TICK))
                        .left_0()
                        .right_0()
                        .h(px(PLOT_H))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .children(lines),
                )
                .child(div().relative().flex().flex_row().children(days)),
        )
}

/// The picked day's numbers, which are also the chart's legend.
fn reading(t: &Theme, w: &Work, tab: Tab, picked: usize) -> impl IntoElement {
    let d = w.days.get(picked).copied().unwrap_or_default();
    let c = time_colors(t);
    let all = match tab {
        Tab::Tokens => vec![(hsla(t.c.blue), "Tokens", tokens(d.tokens))],
        Tab::Time => vec![
            (c[0], "Running", hours(d.running_ms)),
            (c[1], "Waiting", hours(d.waiting_ms)),
            (c[2], "Idle", hours(d.idle_ms)),
        ],
    };
    div()
        .mt(px(8.0))
        .pt(px(10.0))
        .border_t_1()
        .border_color(hsla(t.c.line))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_x(px(12.0))
        .gap_y(px(4.0))
        .text_size(px(12.0))
        .child(
            div()
                .min_w(px(40.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(w.names.get(picked).cloned().unwrap_or_default()),
        )
        .children(all.into_iter().map(|(c, name, v)| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_color(hsla(t.c.fg2))
                .child(swatch(c))
                .child(name)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(t.c.fg))
                        .child(v),
                )
        }))
}

fn swatch(c: Hsla) -> gpui::Div {
    div().size(px(9.0)).flex_none().rounded(px(2.0)).bg(c)
}

/// One bar cut by where the project's tasks stand, over its legend.
pub(super) fn stand(t: &Arc<Theme>, s: &Stand) -> AnyElement {
    let all = [
        ("Waiting for you", s.waiting, hsla(t.c.orange)),
        ("In progress", s.running, hsla(t.c.blue)),
        ("Queued", s.queued, wash(t.c.fg3, 0.8)),
        ("Inbox and backlog", s.early, wash(t.c.fg3, 0.4)),
        ("Done this week", s.done, hsla(t.c.green)),
    ];
    let bar = all.iter().filter(|(_, n, _)| *n > 0).map(|(name, n, c)| {
        #[allow(clippy::cast_precision_loss)]
        let grow = *n as f32;
        div()
            .id(SharedString::from(format!("dash-stand-{name}")))
            .flex_basis(px(0.0))
            .flex_grow(grow)
            .min_w(px(4.0))
            .h_full()
            .rounded(px(2.0))
            .bg(*c)
            .tooltip(Tooltip::text(t, format!("{name}: {}", count(*n, "task"))))
    });
    let legend = all.iter().map(|(name, n, c)| {
        div()
            .flex_1()
            .min_w(px(130.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .child(swatch(*c))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(t.c.fg2))
                    .child(*name),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).child(n.to_string()))
    });
    card(t)
        .px(px(14.0))
        .pt(px(12.0))
        .pb(px(14.0))
        .child(super::counted(
            t,
            path::TASKS,
            t.c.fg3,
            "Where tasks stand",
            s.total(),
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(2.0))
                .h(px(10.0))
                .my(px(12.0))
                .children(bar)
                .when(s.total() == 0, |d| {
                    d.child(div().flex_1().rounded(px(2.0)).bg(hsla(t.c.line2)))
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_x(px(18.0))
                .gap_y(px(7.0))
                .text_size(px(12.0))
                .children(legend)
                // Keeps the fifth name half a row wide.
                .child(div().flex_1().min_w(px(130.0))),
        )
        .into_any_element()
}
