//! Small pieces every screen shares: workspace colours and chips, session handles in their
//! workspace's colour, and an agent's avatar found by name, code name or handle.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, IntoElement, Rgba, Styled as _, div, px};

use super::avatar::{Avatar, color_hex};
use super::hsla;
use super::icon::{Icon, path};
use crate::app::TakoApp;
use crate::selection::SelectText as _;
use crate::theme::{Appearance, Theme, ink_on, parse_color};

/// A workspace colour as the theme shows it: the design's bright hues on dark, deeper ones on
/// light so they read on white.
#[must_use]
pub(crate) fn ws_color(t: &Theme, color: &str) -> Rgba {
    let hex = color_hex(color).to_ascii_lowercase();
    let hex = match (t.appearance, hex.as_str()) {
        (Appearance::Light, "#3fcad8") => "#0a7b8a".to_owned(),
        (Appearance::Light, "#c892ff") => "#7a43cc".to_owned(),
        (Appearance::Light, _) => super::avatar::shade(&hex, -0.3),
        _ => hex,
    };
    parse_color(&hex).unwrap_or(t.c.accent)
}

/// A workspace's code as a small chip in its colour (the design's `.wsc`).
pub(crate) fn ws_chip(t: &Theme, code: &str, color: &str) -> AnyElement {
    let c = ws_color(t, color);
    let mut wash = hsla(c);
    wash.a = 0.15;
    div()
        .flex_none()
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(wash)
        .font(t.fonts.mono.clone())
        .text_size(px(11.0))
        .text_color(hsla(c))
        .child(code.to_owned())
        .into_any_element()
}

/// A session handle (`nova@SHOP-1.be`) in mono, in its workspace's colour.
pub(crate) fn handle(app: &TakoApp, h: &str) -> AnyElement {
    let t = &app.theme;
    let colour = h
        .rsplit_once('.')
        .and_then(|(_, code)| app.ws_color_of(code))
        .unwrap_or(t.c.fg2);
    div()
        .font(t.fonts.mono.clone())
        .text_size(px(12.0))
        .text_color(hsla(colour))
        .truncate()
        .child(h.to_owned())
        .into_any_element()
}

/// A small checkbox: filled in the accent with a tick when on.
pub(crate) fn check(t: &Theme, on: bool) -> AnyElement {
    let c = &t.c;
    div()
        .flex_none()
        .size(px(15.0))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| {
            d.bg(hsla(c.accent))
                .child(Icon::new(path::CHECK, ink_on(c.accent)).size(11.0))
        })
        .when(!on, |d| {
            d.bg(hsla(c.content))
                .border(px(1.3))
                .border_color(hsla(c.line2))
        })
        .into_any_element()
}

fn text(v: &serde_json::Value, k: &str) -> String {
    v.get(k)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

impl TakoApp {
    /// The colour of the current project's workspace with this short code.
    pub(crate) fn ws_color_of(&self, code: &str) -> Option<Rgba> {
        let setup = self.store.setup.as_deref()?;
        let project = self.current_project().map(|p| p.id.clone());
        let w = setup
            .workspaces
            .iter()
            .filter(|w| text(w, "short_code") == code)
            .find(|w| {
                project
                    .as_deref()
                    .is_none_or(|p| text(w, "project_id") == p)
            })
            .or_else(|| {
                setup
                    .workspaces
                    .iter()
                    .find(|w| text(w, "short_code") == code)
            })?;
        Some(ws_color(&self.theme, &text(w, "color")))
    }

    /// The row of the agent called `who`: its name, code name, id, or a handle that starts with
    /// its code name.
    pub(crate) fn agent_row(&self, who: &str) -> Option<&serde_json::Value> {
        let code = who.split('@').next().unwrap_or(who);
        self.store.setup.as_deref()?.agents.iter().find(|a| {
            text(a, "name").eq_ignore_ascii_case(code)
                || text(a, "code_name").eq_ignore_ascii_case(code)
                || text(a, "id") == who
        })
    }

    /// The logo of the CLI that the agent `who` (a handle, code name or id) runs on.
    pub(crate) fn agent_cli_logo(&self, who: &str, size: f32) -> Option<super::cli_logo::CliLogo> {
        let cli = text(self.agent_row(who)?, "cli_adapter_id");
        (!cli.is_empty()).then(|| self.cli_logo(&cli).size(size))
    }

    /// The avatar of the agent called `who` (its name, code name, or a handle that starts with
    /// its code name), ringed in its colour; a grey stand-in for anyone else.
    pub(crate) fn agent_avatar(&self, who: &str, size: f32) -> Avatar {
        match self.agent_row(who) {
            Some(a) => {
                let code_name = text(a, "code_name");
                let look = crate::agents::model::character(
                    &text(a, "icon"),
                    &text(a, "builtin"),
                    &code_name,
                );
                let color = crate::agents::model::color(&text(a, "color"), &look, &code_name);
                Avatar::new(
                    &look,
                    crate::agents::model::outfit(&text(a, "role")),
                    &color,
                )
                .size(size)
                .ring(true)
            }
            None => Avatar::new(
                &crate::agents::model::character("", "", who),
                "human",
                "gray",
            )
            .size(size)
            .ring(true),
        }
    }
}
