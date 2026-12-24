//! Settings helpers for Agent CLIs, and how a keystroke is written.

use gpui::{Context, Keystroke};
use tako_proto::setup::AdapterCodeParams;

use super::model::{self, Adapter, Form};
use crate::app::TakoApp;
use crate::connection::SetupCall;
use crate::keys::plain_key;

/// The agent CLIs Tako ships (their rows can be reset).
pub(crate) const BUILTIN_CLIS: [&str; 6] = ["claude", "codex", "gemini", "opencode", "omp", "pi"];

impl TakoApp {
    pub(super) fn settings_adapters(&self) -> Vec<Adapter> {
        let mut all = self
            .store
            .setup
            .as_deref()
            .map(model::adapters)
            .unwrap_or_default();
        all.retain(|a| self.show_archived || !a.archived);
        // As the list shows them: Tako's own first, then yours, less what the filter hides.
        let query = self.settings_ui.cli_filter.trim().to_lowercase();
        all.retain(|a| {
            query.is_empty()
                || a.name.to_lowercase().contains(&query)
                || a.code.to_lowercase().contains(&query)
        });
        all.sort_by_key(|a| !BUILTIN_CLIS.contains(&a.code.as_str()));
        all
    }

    pub(crate) fn chosen_adapter(&self) -> Option<Adapter> {
        let all = self.settings_adapters();
        let id = self.settings_ui.adapter.as_deref();
        all.iter()
            .find(|a| Some(a.id.as_str()) == id)
            .or_else(|| all.first())
            .cloned()
    }

    pub(super) fn settings_test_adapter(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.chosen_adapter() {
            self.toast(format!("Starting {} --version…", a.code), cx);
            self.projects_send(
                SetupCall::TestAdapter(AdapterCodeParams { code: a.code }),
                cx,
            );
        }
    }

    pub(super) fn adapter_form(&self, duplicate: bool) -> Option<Form> {
        let a = self.chosen_adapter();
        match (duplicate, a) {
            (true, Some(a)) => Some(Form::new_adapter(Some(&a))),
            (false, Some(a)) => Some(Form::edit_adapter(&a)),
            _ => None,
        }
    }

    pub(super) fn reset_adapter(&self) -> Option<SetupCall> {
        self.chosen_adapter()
            .filter(|a| BUILTIN_CLIS.contains(&a.code.as_str()))
            .map(|a| SetupCall::ResetAdapter(AdapterCodeParams { code: a.code }))
    }
}

/// A recorded keystroke as the keybinding table writes it (`cmd-shift-k`, `T`, `escape`).
/// Off macOS, Ctrl is written as `cmd` so the row works on every platform.
pub(crate) fn stroke(ks: &Keystroke) -> Option<String> {
    let m = ks.modifiers;
    let key = ks.key.to_lowercase();
    if matches!(
        key.as_str(),
        "shift" | "control" | "alt" | "platform" | "function" | ""
    ) {
        return None;
    }
    let mac = cfg!(target_os = "macos");
    let cmd = if mac { m.platform } else { m.control };
    let ctrl = mac && m.control;
    if !cmd && !ctrl && !m.alt {
        return plain_key(ks);
    }
    let mut parts = Vec::new();
    if cmd {
        parts.push("cmd");
    }
    if ctrl {
        parts.push("ctrl");
    }
    if m.alt {
        parts.push("alt");
    }
    if m.shift {
        parts.push("shift");
    }
    parts.push(&key);
    Some(parts.join("-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_clis_match_the_seed() {
        let seed = include_str!("../../../tako-db/seed/cli_adapters.toml");
        let codes: Vec<&str> = seed
            .lines()
            .filter_map(|l| l.strip_prefix("code = \""))
            .filter_map(|l| l.strip_suffix('"'))
            .collect();
        assert_eq!(codes, BUILTIN_CLIS);
    }

    #[test]
    fn contexts_read_as_words() {
        assert_eq!(super::super::keymap::place_label("global"), "Everywhere");
        assert_eq!(super::super::keymap::place_label("task_list"), "Task list");
        assert_eq!(super::super::keymap::place_label("watch"), "Watch");
    }
}
