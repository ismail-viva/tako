//! The Model prices sheet (c): every model in the report with its price, in US dollars per
//! million tokens. A price that differs from the built-in one is yours and is kept in the
//! `usage.model_prices` setting; a row left blank goes back to the built-in price.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    MouseButton, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
    relative,
};
use serde_json::{Map, Value};
use tako_proto::setup::SettingSetParams;
use tako_proto::usage::{Kinds, ModelPrice, PriceSource};

use super::model;
use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::{hsla, pop_shadow};
use crate::connection::SetupCall;
use crate::keys::{TextForm, form_clipboard, typed};
use crate::new_task::{Editing, text_box_at};
use crate::selection::SelectText as _;
use crate::textedit::Caret;

/// The setting, and the highest price it takes, as `tako_config::prices` has them.
const SETTING: &str = "usage.model_prices";
const MAX_DOLLARS: f64 = 100_000.0;
/// The price columns, in the order they are shown.
const HEADS: [&str; 4] = ["Input", "Cache write", "Cache read", "Output"];
/// The longest price typed.
const MAX_CHARS: usize = 12;
/// The table's least width; a narrower window scrolls it.
const TABLE_W: f32 = 660.0;
const WIDTHS: [f32; 6] = [0.30, 0.14, 0.14, 0.14, 0.14, 0.14];

/// One model's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PriceRow {
    /// The model.
    pub(crate) model: String,
    /// The prices as typed, in [`HEADS`]' order; empty for none.
    pub(crate) cells: [String; 4],
    built_in: Option<Kinds>,
    more_above: Option<i64>,
}

/// Where a row's price comes from, as it stands in the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum From {
    /// Tako's.
    BuiltIn,
    /// Yours.
    Yours,
    /// It has none.
    Missing,
}

impl From {
    fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "Built in",
            Self::Yours => "Yours",
            Self::Missing => "No price",
        }
    }
}

fn order(k: &Kinds) -> [i64; 4] {
    [k.input, k.cache_write, k.cache_read, k.output]
}

/// Millionths of a dollar as typed: `6.25`, `0.075`, `5`.
fn written(micros: i64) -> String {
    let s = format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000);
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A typed price as dollars: none for an empty cell.
fn dollars(s: &str) -> Result<Option<f64>, String> {
    let s = s.trim().trim_start_matches('$').trim();
    if s.is_empty() {
        return Ok(None);
    }
    let plain = s.chars().all(|c| c.is_ascii_digit() || c == '.');
    s.parse::<f64>()
        .ok()
        .filter(|v| plain && (0.0..=MAX_DOLLARS).contains(v))
        .map(Some)
        .ok_or_else(|| format!("{s} isn't a price from 0 to {MAX_DOLLARS}"))
}

impl PriceRow {
    fn new(p: &ModelPrice) -> Self {
        Self {
            model: p.model.clone(),
            cells: p
                .price
                .map_or_else(Default::default, |k| order(&k).map(written)),
            built_in: p.built_in,
            more_above: p.more_above.filter(|_| p.source == PriceSource::BuiltIn),
        }
    }

    fn blank(&self) -> bool {
        self.cells.iter().all(|c| c.trim().is_empty())
    }

    /// The cells say no more than the built-in price does.
    fn as_built_in(&self) -> bool {
        self.built_in.is_some_and(|k| {
            order(&k)
                .iter()
                .zip(&self.cells)
                .all(|(k, c)| written(*k) == c.trim())
        })
    }

    pub(crate) fn from(&self) -> From {
        match (self.blank(), self.built_in) {
            (true, None) => From::Missing,
            (true, Some(_)) => From::BuiltIn,
            (false, _) if self.as_built_in() => From::BuiltIn,
            _ => From::Yours,
        }
    }

    /// The price to keep, if it is yours; else which cell is wrong, and how.
    fn value(&self) -> Result<Option<Value>, (usize, String)> {
        if self.from() != From::Yours {
            return Ok(None);
        }
        let mut out = Map::new();
        for (i, key) in ["input", "cache_write", "cache_read", "output"]
            .into_iter()
            .enumerate()
        {
            match dollars(&self.cells[i]).map_err(|e| (i, format!("{}: {e}", self.model)))? {
                Some(v) => {
                    out.insert(key.to_owned(), Value::from(v));
                }
                None if i == 0 || i == 3 => {
                    return Err((
                        i,
                        format!("{} needs an input and an output price", self.model),
                    ));
                }
                None => {}
            }
        }
        Ok(Some(Value::Object(out)))
    }
}

/// The open sheet.
#[derive(Debug, Default)]
pub(crate) struct Sheet {
    /// Its rows.
    pub(crate) rows: Vec<PriceRow>,
    /// The cell typed in: its row and its column.
    pub(crate) at: (usize, usize),
    /// Why it can't be saved.
    pub(crate) error: Option<String>,
    /// takod is asked to save it.
    pub(crate) saving: bool,
    caret: Caret,
    scroll: ScrollHandle,
}

impl Sheet {
    /// A sheet of `prices`, at the first model that has none.
    pub(crate) fn new(prices: &[ModelPrice]) -> Self {
        let rows: Vec<PriceRow> = prices.iter().map(PriceRow::new).collect();
        let first = rows.iter().position(|r| r.from() == From::Missing);
        Self {
            rows,
            at: (first.unwrap_or(0), 0),
            ..Self::default()
        }
    }

    fn go(&mut self, row: usize, col: usize) {
        self.at = (row, col);
        self.caret.reset();
        self.scroll.scroll_to_item(row);
    }

    /// `by` cells on, row after row, going round.
    fn step(&mut self, by: isize) {
        let n = self.rows.len() * 4;
        let to = crate::keys::wrap(self.at.0 * 4 + self.at.1, by, n);
        self.go(to / 4, to % 4);
    }

    fn row_step(&mut self, by: isize) {
        let to = crate::keys::wrap(self.at.0, by, self.rows.len());
        self.go(to, self.at.1);
    }

    /// The setting's new value: your prices, by model.
    pub(crate) fn value(&mut self) -> Option<Value> {
        let mut out = Map::new();
        for i in 0..self.rows.len() {
            match self.rows[i].value() {
                Ok(Some(v)) => {
                    out.insert(self.rows[i].model.clone(), v);
                }
                Ok(None) => {}
                Err((col, why)) => {
                    self.go(i, col);
                    self.error = Some(why);
                    return None;
                }
            }
        }
        Some(Value::Object(out))
    }

    fn cell(&mut self) -> Option<&mut String> {
        self.rows
            .get_mut(self.at.0)
            .and_then(|r| r.cells.get_mut(self.at.1))
    }
}

impl TextForm for Sheet {
    fn type_text(&mut self, text: &str) {
        let mut caret = self.caret;
        if let Some(cell) = self.cell() {
            caret.insert(cell, text, Some(MAX_CHARS));
        }
        self.caret = caret;
        self.error = None;
    }

    fn field_text(&self) -> Option<String> {
        let cell = self.rows.get(self.at.0)?.cells.get(self.at.1)?;
        Some(self.caret.copied(cell))
    }

    fn clear_field(&mut self) {
        let mut caret = self.caret;
        if let Some(cell) = self.cell() {
            caret.cut(cell);
        }
        self.caret = caret;
    }
}

impl TakoApp {
    /// c: opens the sheet, with the prices of the models in the report.
    pub(crate) fn usage_prices(&mut self, cx: &mut Context<Self>) {
        self.usage.menu = None;
        self.usage.dates = None;
        let Some(Ok(report)) = &self.usage.report else {
            return;
        };
        if report.prices.is_empty() {
            self.toast("No model has been used in this range".into(), cx);
            return;
        }
        self.usage.sheet = Some(Sheet::new(&report.prices));
        cx.notify();
    }

    fn usage_prices_save(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.usage.sheet.as_mut().filter(|s| !s.saving) else {
            return;
        };
        sheet.error = None;
        let value = sheet.value();
        cx.notify();
        let Some(value) = value else {
            return;
        };
        let call = SetupCall::SetSetting(SettingSetParams {
            key: SETTING.to_owned(),
            scope: "global".to_owned(),
            scope_id: None,
            value,
        });
        let sent = self.projects_send(call, cx);
        if let Some(sheet) = self.usage.sheet.as_mut() {
            sheet.saving = sent;
        }
    }

    /// takod's answer to a save; false when none was on its way.
    pub(crate) fn usage_prices_done(
        &mut self,
        result: &Result<String, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sheet) = self.usage.sheet.as_mut().filter(|s| s.saving) else {
            return false;
        };
        sheet.saving = false;
        match result {
            Ok(_) => {
                self.usage.sheet = None;
                self.toast("Model prices saved".into(), cx);
            }
            Err(why) => sheet.error = Some(why.clone()),
        }
        cx.notify();
        true
    }

    /// A key in the sheet, which takes them all but those with ⌘ or Ctrl that it has no use for.
    pub(crate) fn usage_sheet_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(sheet) = self.usage.sheet.as_mut() else {
            return false;
        };
        if ks.key == "escape" {
            self.usage.sheet = None;
            cx.notify();
            return true;
        }
        if sheet.saving {
            return true;
        }
        cx.notify();
        match ks.key.as_str() {
            "enter" => self.usage_prices_save(cx),
            "tab" => sheet.step(if ks.modifiers.shift { -1 } else { 1 }),
            "up" => sheet.row_step(-1),
            "down" => sheet.row_step(1),
            _ => {
                if form_clipboard(sheet, ks, cx) {
                    return true;
                }
                let mut caret = sheet.caret;
                let used = sheet.cell().and_then(|c| caret.key(c, ks, false));
                sheet.caret = caret;
                match (used, typed(ks)) {
                    (Some(changed), _) => {
                        if changed {
                            sheet.error = None;
                        }
                    }
                    (None, Some(text)) => sheet.type_text(text),
                    (None, None) => {
                        let m = ks.modifiers;
                        return !(m.platform || m.control);
                    }
                }
            }
        }
        true
    }

    /// The sheet over the window.
    pub(crate) fn usage_prices_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.usage.sheet.as_ref()?;
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let cell = |i: usize| div().w(relative(WIDTHS[i])).flex_none().px(px(10.0));
        let head = div()
            .flex()
            .flex_none()
            .h(px(30.0))
            .items_center()
            .border_b_1()
            .border_color(hsla(c.line))
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(c.fg3))
            .child(cell(0).child("Model"))
            .children(HEADS.iter().enumerate().map(|(i, h)| cell(i + 1).child(*h)))
            .child(cell(5).child("From"));
        let rows = sheet.rows.iter().enumerate().map(|(i, row)| {
            let from = row.from();
            let missing = from == From::Missing;
            let note = row.more_above.filter(|_| from == From::BuiltIn).map(|n| {
                format!(
                    "More for prompts over {}",
                    model::tokens(n).replace(".0", "")
                )
            });
            div()
                .flex()
                .items_center()
                .min_h(px(42.0))
                .child(
                    cell(0)
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(12.0))
                                .font_weight(FontWeight::BOLD)
                                .truncate()
                                .child(row.model.clone()),
                        )
                        .children(note.map(|n| {
                            div()
                                .text_size(px(11.0))
                                .text_color(hsla(c.fg3))
                                .truncate()
                                .child(n)
                        })),
                )
                .children((0..4).map(|col| {
                    cell(col + 1).child(self.usage_price_cell(sheet, i, col, missing, cx))
                }))
                .child(
                    cell(5)
                        .text_size(px(12.0))
                        .text_color(hsla(if missing { c.orange } else { c.fg3 }))
                        .child(from.label()),
                )
        });
        let table = div()
            .id("usage-prices-x")
            .overflow_x_scroll()
            .px(px(10.0))
            .child(
                div()
                    .min_w(px(TABLE_W))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(head)
                    .child(
                        div()
                            .id("usage-prices-rows")
                            .track_scroll(&sheet.scroll)
                            .max_h(px((self.height - 260.0).clamp(84.0, 420.0)))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(rows),
                    ),
            );
        let note = match &sheet.error {
            Some(e) => (e.clone(), c.red),
            None => (
                "Yours count for every prompt length. Clear a row to go back to the built-in \
                 price. A model with no price still counts toward tokens."
                    .to_owned(),
                c.fg3,
            ),
        };
        let panel = div()
            .id("usage-prices")
            .debug_selector(|| "usage-prices".into())
            .w(px(780.0_f32.min(self.width - 32.0)))
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .overflow_hidden()
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(20.0))
                    .pt(px(18.0))
                    .pb(px(12.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .line_height(px(24.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Model prices"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .text_color(hsla(c.fg2))
                            .child(
                                "US dollars per 1M tokens. Tako uses these to estimate cost. \
                                 Changing one updates every range.",
                            ),
                    ),
            )
            .child(table)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(20.0))
                    .pt(px(14.0))
                    .pb(px(18.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.5))
                            .line_height(px(16.0))
                            .text_color(hsla(note.1))
                            .child(note.0),
                    )
                    .child(
                        Button::new(&t, "usage-prices-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.usage.sheet = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(&t, "usage-prices-save", "Save")
                            .kind(ButtonKind::Primary)
                            .shortcut("⏎")
                            .disabled(sheet.saving)
                            .on_click(cx.listener(|app, _, _, cx| app.usage_prices_save(cx))),
                    ),
            );
        Some(
            div()
                .id("usage-prices-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(c.scrim))
                .occlude()
                .child(panel)
                .into_any_element(),
        )
    }

    fn usage_price_cell(
        &self,
        sheet: &Sheet,
        row: usize,
        col: usize,
        missing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let on = sheet.at == (row, col);
        let edit = on.then(|| {
            Editing::of(
                sheet.caret,
                Some(cx.entity().downgrade()),
                |app, at, extend| {
                    if let Some(s) = app.usage.sheet.as_mut() {
                        let mut caret = s.caret;
                        if let Some(cell) = s.cell() {
                            caret.place(cell, at, extend);
                        }
                        s.caret = caret;
                    }
                },
            )
        });
        let text = &sheet.rows[row].cells[col];
        div()
            .id(SharedString::from(format!("usage-price-{row}-{col}")))
            .debug_selector(move || format!("usage-price-{row}-{col}"))
            .rounded(px(t.radii.input))
            .when(missing && !on, |d| {
                d.shadow(vec![gpui::BoxShadow {
                    color: hsla(t.c.orange),
                    offset: gpui::point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(1.0),
                    inset: false,
                }])
            })
            .font(t.fonts.mono.clone())
            .text_size(px(12.0))
            .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                if let Some(s) = app.usage.sheet.as_mut().filter(|s| s.at != (row, col)) {
                    s.go(row, col);
                    cx.notify();
                }
            }))
            .child(text_box_at(t, text, "—", on, false, edit))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    fn kinds(input: i64, cache_write: i64, cache_read: i64, output: i64) -> Kinds {
        Kinds {
            input,
            cache_write,
            cache_read,
            output,
        }
    }

    fn price(model: &str, source: PriceSource, price: Option<Kinds>) -> ModelPrice {
        ModelPrice {
            model: model.into(),
            source,
            price,
            built_in: price.filter(|_| source == PriceSource::BuiltIn),
            more_above: None,
        }
    }

    /// Only prices that differ from Tako's are kept, and a blank row goes back to Tako's.
    #[test]
    fn a_sheet_keeps_only_your_prices() {
        let opus = kinds(5_000_000, 6_250_000, 500_000, 25_000_000);
        let mut s = Sheet::new(&[
            price("opus", PriceSource::BuiltIn, Some(opus)),
            price(
                "own",
                PriceSource::Yours,
                Some(kinds(75_000, 0, 0, 300_000)),
            ),
            price("new", PriceSource::Missing, None),
        ]);
        assert_eq!(s.at, (2, 0), "it opens where a price is missing");
        assert_eq!(s.rows[0].cells, ["5", "6.25", "0.5", "25"]);
        assert_eq!(s.rows[1].cells, ["0.075", "0", "0", "0.3"]);
        let own = json!({"input": 0.075, "cache_write": 0.0, "cache_read": 0.0, "output": 0.3});
        assert_eq!(s.value(), Some(json!({ "own": own })));

        // The new one needs both its input and its output price.
        s.type_text("1.5");
        assert_eq!(s.rows[2].from(), From::Yours);
        assert_eq!(s.value(), None);
        assert_eq!(s.at, (2, 3));
        assert!(s.error.as_deref().unwrap().contains("new needs an input"));
        s.type_text("$6");
        assert_eq!(s.error, None);
        let new = json!({"input": 1.5, "output": 6.0});
        assert_eq!(s.value(), Some(json!({ "own": own, "new": new })));

        // A changed built-in price is yours until it's put back or cleared.
        s.rows[0].cells[0] = "4".into();
        assert_eq!(s.rows[0].from(), From::Yours);
        s.rows[0].cells = Default::default();
        assert_eq!(s.rows[0].from(), From::BuiltIn);
        s.rows[1].cells = Default::default();
        assert_eq!(s.rows[1].from(), From::Missing);
        assert_eq!(s.value(), Some(json!({ "new": new })));

        for bad in ["x", "-1", "1e3", "inf", "1000001", "1,5"] {
            s.rows[2].cells[0] = bad.into();
            assert_eq!(s.value(), None, "{bad}");
        }
    }

    #[test]
    fn the_setting_is_takod_s() {
        assert_eq!(SETTING, tako_config::prices::SETTING);
        assert!((MAX_DOLLARS - tako_config::prices::MAX_DOLLARS).abs() < f64::EPSILON);
    }

    #[test]
    fn cells_go_round() {
        let mut s = Sheet::new(&[
            price("a", PriceSource::Missing, None),
            price("b", PriceSource::Missing, None),
        ]);
        s.step(-1);
        assert_eq!(s.at, (1, 3));
        s.step(1);
        assert_eq!(s.at, (0, 0));
        s.row_step(1);
        assert_eq!(s.at, (1, 0));
    }
}
