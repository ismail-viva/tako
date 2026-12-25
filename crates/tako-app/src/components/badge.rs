//! Small labels: status pills, priority tags, count badges and keycaps.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{App, FontWeight, IntoElement, RenderOnce, SharedString, Styled as _, Window, div, px};

use super::icon::{Glyph, Icon, path};
use super::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::{Theme, ink_on};

/// A status's label as the design writes it (`in_progress` → "In progress", `todo` →
/// "Queued").
#[must_use]
pub(crate) fn status_label(status: &str) -> String {
    match status {
        "todo" => "Queued".into(),
        "waiting_approval" => "Waiting".into(),
        other => {
            let words = other.replace('_', " ");
            let mut chars = words.chars();
            chars.next().map_or_else(String::new, |f| {
                f.to_uppercase().collect::<String>() + chars.as_str()
            })
        }
    }
}

/// A status pill: a dot and the label, in the status's colour on its wash.
#[derive(IntoElement)]
pub(crate) struct StatusBadge {
    theme: Arc<Theme>,
    status: SharedString,
    label: Option<SharedString>,
    mark: Option<(Glyph, gpui::Rgba)>,
}

impl StatusBadge {
    /// A pill for `status` (any task, item, session, check or message status).
    pub(crate) fn new(theme: &Arc<Theme>, status: impl Into<SharedString>) -> Self {
        Self {
            theme: Arc::clone(theme),
            status: status.into(),
            label: None,
            mark: None,
        }
    }

    /// Overrides the label.
    #[must_use]
    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// An icon in place of the dot, and the pill's colour.
    #[must_use]
    pub(crate) fn mark(mut self, glyph: Glyph, color: gpui::Rgba) -> Self {
        self.mark = Some((glyph, color));
        self
    }
}

impl RenderOnce for StatusBadge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let col = self
            .mark
            .map_or_else(|| t.status_color(&self.status), |(_, col)| col);
        let label = self
            .label
            .unwrap_or_else(|| status_label(&self.status).into());
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(5.0))
            .h(px(20.0))
            .px(px(8.0))
            .rounded(px(10.0))
            .bg(wash(col, 0.15))
            .text_color(hsla(col))
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::MEDIUM)
            .child(match self.mark {
                Some((glyph, _)) => Icon::new(glyph, col).size(12.0).into_any_element(),
                None => div()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(hsla(col))
                    .into_any_element(),
            })
            .child(label)
    }
}

/// A priority tag, `P0` to `P4`, in mono on its colour's wash.
#[derive(IntoElement)]
pub(crate) struct PriorityBadge {
    theme: Arc<Theme>,
    priority: u8,
}

impl PriorityBadge {
    /// A tag for priority 0 (highest) to 4.
    pub(crate) fn new(theme: &Arc<Theme>, priority: u8) -> Self {
        Self {
            theme: Arc::clone(theme),
            priority: priority.min(4),
        }
    }
}

impl RenderOnce for PriorityBadge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let col = t.priority_color(self.priority);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(16.0))
            .px(px(4.0))
            .rounded(px(t.radii.chip))
            .bg(wash(col, 0.14))
            .text_color(hsla(col))
            .font(t.fonts.mono.clone())
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(format!("P{}", self.priority))
    }
}

/// A task's own profile as a small tag: `ECO`, `BAL` or `PERF`.
#[derive(IntoElement)]
pub(crate) struct ProfileBadge {
    theme: Arc<Theme>,
    profile: String,
}

impl ProfileBadge {
    /// A tag for `profile` (`economy`, `balanced` or `performance`).
    pub(crate) fn new(theme: &Arc<Theme>, profile: &str) -> Self {
        Self {
            theme: Arc::clone(theme),
            profile: profile.to_owned(),
        }
    }
}

/// The colour a profile is shown in.
pub(crate) fn profile_color(t: &Theme, profile: &str) -> gpui::Rgba {
    match profile {
        "economy" => t.c.green,
        "performance" => t.c.orange,
        _ => t.c.blue,
    }
}

impl RenderOnce for ProfileBadge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let col = profile_color(t, &self.profile);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(16.0))
            .px(px(4.0))
            .rounded(px(t.radii.chip))
            .bg(wash(col, 0.14))
            .text_color(hsla(col))
            .font(t.fonts.mono.clone())
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(match self.profile.as_str() {
                "economy" => "ECO",
                "performance" => "PERF",
                _ => "BAL",
            })
    }
}

/// A filled tag for what is urgent: a task of the highest priority.
#[derive(IntoElement)]
pub(crate) struct UrgentTag {
    theme: Arc<Theme>,
}

impl UrgentTag {
    /// The tag.
    pub(crate) fn new(theme: &Arc<Theme>) -> Self {
        Self {
            theme: Arc::clone(theme),
        }
    }
}

impl RenderOnce for UrgentTag {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let ink = ink_on(t.c.red);
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(20.0))
            .pl(px(5.0))
            .pr(px(8.0))
            .rounded(px(t.radii.chip))
            .bg(hsla(t.c.red))
            .text_color(hsla(ink))
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::SEMIBOLD)
            .child(Icon::new(path::FLAG, ink).size(12.0))
            .child("Urgent")
    }
}

/// A count (the sidebar's Needs you badge): dark text on orange.
#[derive(IntoElement)]
pub(crate) struct CountBadge {
    theme: Arc<Theme>,
    count: u64,
}

impl CountBadge {
    /// A badge showing `count`.
    pub(crate) fn new(theme: &Arc<Theme>, count: u64) -> Self {
        Self {
            theme: Arc::clone(theme),
            count,
        }
    }
}

impl RenderOnce for CountBadge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(px(18.0))
            .h(px(18.0))
            .px(px(6.0))
            .rounded(px(9.0))
            .bg(hsla(t.c.orange))
            .text_color(hsla(ink_on(t.c.orange)))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(if self.count > 99 {
                "99+".to_owned()
            } else {
                self.count.to_string()
            })
    }
}

/// A keycap (`⌘K`, `g t`).
#[derive(IntoElement)]
pub(crate) struct Kbd {
    theme: Arc<Theme>,
    keys: SharedString,
}

impl Kbd {
    /// A keycap showing `keys`.
    pub(crate) fn new(theme: &Arc<Theme>, keys: impl Into<SharedString>) -> Self {
        Self {
            theme: Arc::clone(theme),
            keys: keys.into(),
        }
    }
}

impl RenderOnce for Kbd {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(px(18.0))
            .h(px(18.0))
            .px(px(5.0))
            .rounded(px(t.radii.chip))
            .bg(hsla(t.c.raised2))
            .border_1()
            .border_b_2()
            .border_color(hsla(t.c.line))
            .text_color(hsla(t.c.fg2))
            .font(t.fonts.mono.clone())
            .text_size(px(10.5))
            // A command without keys shows none.
            .when(self.keys.is_empty(), |d| d.hidden())
            .child(self.keys)
    }
}

#[cfg(test)]
mod tests {
    use super::status_label;

    #[test]
    fn status_labels_read_like_the_design() {
        assert_eq!(status_label("in_progress"), "In progress");
        assert_eq!(status_label("awaiting_approval"), "Awaiting approval");
        assert_eq!(status_label("todo"), "Queued");
        assert_eq!(status_label("waiting_approval"), "Waiting");
        assert_eq!(status_label(""), "");
    }
}
