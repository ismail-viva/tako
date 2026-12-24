//! What each model costs: the built-in prices (`model_prices.toml`, compiled in, so a new
//! release updates them) and yours over them, kept whole in the `usage.model_prices` setting.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::Value;
use tako_core::tokens::{MILLION, PROMPT_STEPS, Price, Rates};

/// The setting that holds your prices: `{model: {input, cache_write, cache_read, output}}`, in
/// US dollars per million tokens. The two cache prices may be left out.
pub const SETTING: &str = "usage.model_prices";
/// The highest price taken, in dollars per million tokens.
pub const MAX_DOLLARS: f64 = 100_000.0;
/// The most models, and the longest model name, taken.
const MAX_MODELS: usize = 500;
const MAX_NAME: usize = 200;

/// Rates as written, in dollars per million tokens.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    input: f64,
    cache_write: Option<f64>,
    cache_read: Option<f64>,
    output: f64,
}

impl Written {
    /// As [`Rates`], or none when a price isn't from 0 to [`MAX_DOLLARS`].
    fn rates(self, cache_write_1h: Option<f64>) -> Option<Rates> {
        let write = self.cache_write.unwrap_or(self.input);
        Some(Rates {
            input: millionths(self.input)?,
            cache_write: millionths(write)?,
            cache_write_long: millionths(cache_write_1h.unwrap_or(write))?,
            cache_read: millionths(self.cache_read.unwrap_or(self.input))?,
            output: millionths(self.output)?,
        })
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn millionths(dollars: f64) -> Option<i64> {
    (0.0..=MAX_DOLLARS)
        .contains(&dollars)
        .then(|| (dollars * MILLION as f64).round() as i64)
}

#[derive(Deserialize)]
struct Model {
    input: f64,
    cache_write: Option<f64>,
    cache_write_1h: Option<f64>,
    cache_read: Option<f64>,
    output: f64,
    above: Option<Above>,
}

#[derive(Deserialize)]
struct Above {
    prompt: i64,
    input: f64,
    cache_write: Option<f64>,
    cache_write_1h: Option<f64>,
    cache_read: Option<f64>,
    output: f64,
}

#[derive(Deserialize)]
struct File {
    models: BTreeMap<String, Model>,
}

impl Model {
    fn price(&self) -> Option<Price> {
        let above = match &self.above {
            None => None,
            Some(a) => {
                let written = Written {
                    input: a.input,
                    cache_write: a.cache_write,
                    cache_read: a.cache_read,
                    output: a.output,
                };
                PROMPT_STEPS.contains(&a.prompt).then_some(())?;
                Some((a.prompt, written.rates(a.cache_write_1h)?))
            }
        };
        let written = Written {
            input: self.input,
            cache_write: self.cache_write,
            cache_read: self.cache_read,
            output: self.output,
        };
        Some(Price {
            rates: written.rates(self.cache_write_1h)?,
            above,
        })
    }
}

/// The built-in prices, by model. A test checks that every one in the file is read.
static BUILT_IN: LazyLock<BTreeMap<String, Price>> = LazyLock::new(|| {
    toml::from_str::<File>(include_str!("../model_prices.toml"))
        .map(|f| {
            f.models
                .into_iter()
                .filter_map(|(name, m)| Some((name, m.price()?)))
                .collect()
        })
        .unwrap_or_default()
});

/// The built-in price of `model`: by its name, or its name without the release date or the
/// `[1m]` some CLIs put after it.
#[must_use]
pub fn built_in(model: &str) -> Option<&'static Price> {
    let name = model.split_once('[').map_or(model, |(name, _)| name);
    BUILT_IN.get(name).or_else(|| BUILT_IN.get(undated(name)?))
}

/// `name` without a `-20251001` or `-2026-04-23` at its end.
fn undated(name: &str) -> Option<&str> {
    let start = name
        .trim_end_matches(|c: char| c.is_ascii_digit() || c == '-')
        .len();
    let tail = &name[start..];
    for len in [9, 11] {
        let Some(cut) = tail.len().checked_sub(len) else {
            continue;
        };
        let date = &tail[cut..];
        let dashes = date.bytes().filter(|b| *b == b'-').count();
        let shape = date.starts_with('-')
            && if len == 9 {
                dashes == 1 && date[1..].starts_with("20")
            } else {
                dashes == 3 && date.as_bytes()[5] == b'-' && date.as_bytes()[8] == b'-'
            };
        if shape {
            return Some(&name[..start + cut]);
        }
    }
    None
}

/// Your prices, from [`SETTING`]'s value.
///
/// # Errors
///
/// What is wrong with the value, as the rest of a sentence.
pub fn yours(value: &Value) -> Result<BTreeMap<String, Price>, String> {
    let Value::Object(models) = value else {
        return Err("must be models with their prices".into());
    };
    if models.len() > MAX_MODELS {
        return Err(format!("takes at most {MAX_MODELS} models"));
    }
    let mut out = BTreeMap::new();
    for (name, v) in models {
        if name.trim().is_empty() || name.len() > MAX_NAME {
            return Err("has a model with no name, or too long a one".into());
        }
        let rates = Written::deserialize(v)
            .map_err(|e| format!("can't take the prices of {name}: {e}"))?
            .rates(None)
            .ok_or_else(|| {
                format!("can't take the prices of {name}: each must be from 0 to {MAX_DOLLARS}")
            })?;
        out.insert(name.clone(), Price { rates, above: None });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_built_in_price_is_read() {
        let file: toml::Table = toml::from_str(include_str!("../model_prices.toml")).unwrap();
        let models = file["models"].as_table().unwrap();
        assert!(models.len() > 30);
        for name in models.keys() {
            let p = built_in(name).unwrap_or_else(|| panic!("{name} wasn't read"));
            assert!(
                p.rates.input > 0 && p.rates.output >= p.rates.input,
                "{name}"
            );
            assert!(p.rates.cache_read < p.rates.input, "{name}");
            assert!(p.rates.cache_write_long >= p.rates.cache_write, "{name}");
            if let Some((_, above)) = p.above {
                assert!(above.input > p.rates.input, "{name}");
            }
        }
        let opus = built_in("claude-opus-5-6").unwrap();
        assert_eq!(opus.rates.cache_write_long, 8_000_000);
        let luna = built_in("gpt-6-luna").unwrap();
        assert_eq!(luna.above.unwrap().1.cache_read, 20_000);
    }

    #[test]
    fn a_dated_name_has_its_model_s_price() {
        for (dated, name) in [
            ("claude-haiku-4-5-20251001", "claude-haiku-4-5"),
            ("claude-opus-4-8[1m]", "claude-opus-4-8"),
            ("gpt-5.5-2026-04-23", "gpt-5.5"),
            ("claude-sonnet-4-20250514", "claude-sonnet-4"),
        ] {
            assert!(built_in(name).is_some(), "{name}");
            assert_eq!(built_in(dated), built_in(name), "{dated}");
        }
        for none in [
            "",
            "claude",
            "gpt-5-nano",
            "claude-opus-4-9",
            "-20251001",
            "é-20251001",
        ] {
            assert_eq!(built_in(none), None, "{none}");
        }
    }

    #[test]
    fn yours_are_checked() {
        let v = json!({"m": {"input": 1.25, "output": 10, "cache_read": 0.125}});
        let p = yours(&v).unwrap()["m"];
        assert_eq!(p.rates.cache_read, 125_000);
        // A cache price left out is the input price.
        assert_eq!(p.rates.cache_write, 1_250_000);
        assert_eq!(p.rates.cache_write_long, 1_250_000);
        for bad in [
            json!([]),
            json!({"": {"input": 1, "output": 1}}),
            json!({"m": {"input": 1}}),
            json!({"m": {"input": -1, "output": 1}}),
            json!({"m": {"input": 1e9, "output": 1}}),
            json!({"m": {"input": "1", "output": 1}}),
            json!({"m": {"input": 1, "output": 1, "other": 1}}),
        ] {
            assert!(yours(&bad).is_err(), "{bad}");
        }
    }
}
