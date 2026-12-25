//! The stage strip: a task's stages and delivery steps as short segments, each in the colour of
//! how it stands. The Dashboard, the board and the task page all show this one.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use tako_proto::setup::SummaryStage;

use super::hsla;
use super::tooltip::Tooltip;
use crate::theme::Theme;

/// The most steps that have room for a name each; with more, the strip says where it is.
const NAMED: usize = 10;

/// A step's colour by its state; none for one that hasn't begun.
pub(crate) fn step_color(t: &Theme, state: &str) -> Option<Rgba> {
    Some(match state {
        "running" => t.c.blue,
        "waiting" => t.c.orange,
        "done" => t.c.green,
        "failed" => t.c.red,
        "skipped" => t.c.gray,
        _ => return None,
    })
}

/// A step's state in words, for its tooltip and screen readers.
pub(crate) fn step_words(state: &str) -> &'static str {
    match state {
        "running" => "running",
        "waiting" => "waits for you",
        "done" => "done",
        "failed" => "failed",
        "skipped" => "skipped",
        _ => "not started",
    }
}

/// The whole strip in one sentence: `Analyze done, Build running, Test not started`.
pub(crate) fn strip_words(steps: &[SummaryStage]) -> String {
    steps
        .iter()
        .map(|s| format!("{} {}", s.name, step_words(&s.state)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A strip of steps.
#[derive(IntoElement)]
pub(crate) struct Strip {
    theme: Arc<Theme>,
    id: SharedString,
    steps: Vec<SummaryStage>,
    names: bool,
}

impl Strip {
    /// `steps` as segments, each with its name and state in a tooltip.
    pub(crate) fn new(
        theme: &Arc<Theme>,
        id: impl Into<SharedString>,
        steps: &[SummaryStage],
    ) -> Self {
        Self {
            theme: Arc::clone(theme),
            id: id.into(),
            steps: steps.to_vec(),
            names: false,
        }
    }

    /// Each step's name under its segment, while they fit.
    #[must_use]
    pub(crate) fn names(mut self) -> Self {
        self.names = self.steps.len() <= NAMED;
        self
    }
}

impl RenderOnce for Strip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let words = strip_words(&self.steps);
        let (id, names) = (self.id, self.names);
        let segments = self.steps.into_iter().enumerate().map(|(i, s)| {
            let c = step_color(t, &s.state);
            let on = matches!(s.state.as_str(), "running" | "waiting" | "failed");
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .flex_1()
                .flex_basis(px(0.0))
                .min_w_0()
                .tooltip(Tooltip::text(
                    t,
                    format!("{}: {}", s.name, step_words(&s.state)),
                ))
                // Room above and below, or a segment is too thin to point at.
                .py(px(if names { 0.0 } else { 3.0 }))
                .child(
                    div()
                        .h(px(5.0))
                        .rounded(px(3.0))
                        .bg(hsla(c.unwrap_or(t.c.raised2)))
                        // On a raised card, a step to come would melt into it.
                        .when(c.is_none(), |d| {
                            d.border_1().border_color(hsla(t.c.line2))
                        })
                        .when(s.state == "skipped", |d| d.opacity(0.5)),
                )
                .when(names, |d| {
                    d.child(
                        div()
                            .mt(px(4.0))
                            .truncate()
                            .text_size(px(11.0))
                            .line_height(px(14.0))
                            .text_color(hsla(match c {
                                Some(c) if on => c,
                                _ => t.c.fg3,
                            }))
                            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(s.name),
                    )
                })
        });
        let selector = id.clone();
        div()
            .id(id.clone())
            .debug_selector(move || selector.to_string())
            .role(gpui::Role::ProgressIndicator)
            .aria_label(SharedString::from(words))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .gap(px(4.0))
            .children(segments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_reads_as_a_sentence() {
        let step = |name: &str, state: &str| SummaryStage {
            key: String::new(),
            name: name.into(),
            state: state.into(),
        };
        let words = strip_words(&[
            step("Analyze", "done"),
            step("Your OK", "waiting"),
            step("Merge", "todo"),
        ]);
        assert_eq!(
            words,
            "Analyze done, Your OK waits for you, Merge not started"
        );
    }
}
