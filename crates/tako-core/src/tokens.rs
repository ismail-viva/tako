//! Tokens by kind and what they cost: the split a CLI's transcript reports, a model's prices
//! and the estimate they make together.
//!
//! Prices are in millionths of a US dollar per million tokens ($2.50 per 1M is `2_500_000`), so
//! a cost in millionths of a dollar is `tokens * price / 1_000_000`.

/// Millionths in a dollar, and tokens a price is for.
pub const MILLION: i64 = 1_000_000;

/// Prompt lengths (input tokens of one request, cached ones included) above which some model
/// costs more. Usage is summed apart between them, so each request gets its own price.
pub const PROMPT_STEPS: [i64; 3] = [100_000, 200_000, 272_000];

/// One request's tokens by kind, or a sum of them. The kinds don't overlap: `input` is what
/// wasn't read from or written to the prompt cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Split {
    /// Input tokens at the full price.
    pub input: i64,
    /// Input tokens written to the prompt cache.
    pub cache_write: i64,
    /// Of `cache_write`, the ones kept for an hour, which some models charge more for.
    pub cache_write_long: i64,
    /// Input tokens read from the prompt cache.
    pub cache_read: i64,
    /// Output tokens, thinking included.
    pub output: i64,
}

impl Split {
    /// Every token in it.
    #[must_use]
    pub fn total(&self) -> i64 {
        [self.input, self.cache_write, self.cache_read, self.output]
            .into_iter()
            .fold(0, i64::saturating_add)
    }
}

/// A model's prices, in millionths of a dollar per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rates {
    /// Input tokens.
    pub input: i64,
    /// Prompt cache writes.
    pub cache_write: i64,
    /// Prompt cache writes kept for an hour.
    pub cache_write_long: i64,
    /// Prompt cache reads.
    pub cache_read: i64,
    /// Output tokens.
    pub output: i64,
}

/// A cost by kind, in millionths of a dollar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cost {
    /// Input tokens.
    pub input: i64,
    /// Prompt cache writes.
    pub cache_write: i64,
    /// Prompt cache reads.
    pub cache_read: i64,
    /// Output tokens.
    pub output: i64,
}

impl Rates {
    /// What `split` costs at these prices, each kind rounded to a millionth of a dollar.
    #[must_use]
    pub fn cost(&self, split: &Split) -> Cost {
        let long = split.cache_write_long.clamp(0, split.cache_write.max(0));
        Cost {
            input: price(&[(split.input, self.input)]),
            cache_write: price(&[
                (split.cache_write - long, self.cache_write),
                (long, self.cache_write_long),
            ]),
            cache_read: price(&[(split.cache_read, self.cache_read)]),
            output: price(&[(split.output, self.output)]),
        }
    }
}

fn price(parts: &[(i64, i64)]) -> i64 {
    let sum: i128 = parts
        .iter()
        .map(|(tokens, rate)| i128::from(*tokens) * i128::from(*rate))
        .sum();
    let million = i128::from(MILLION);
    i64::try_from((sum + million / 2) / million).unwrap_or(i64::MAX)
}

/// A model's price: its rates, and the ones for requests with a longer prompt if they differ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Price {
    /// The usual rates.
    pub rates: Rates,
    /// `(prompt, rates)`: what a request with more than `prompt` input tokens costs. `prompt`
    /// is one of [`PROMPT_STEPS`].
    pub above: Option<(i64, Rates)>,
}

impl Price {
    /// The rates of a request whose prompt is longer than the first `band` of [`PROMPT_STEPS`].
    #[must_use]
    pub fn at(&self, band: usize) -> &Rates {
        match &self.above {
            Some((prompt, rates)) if PROMPT_STEPS.iter().take(band).any(|s| s >= prompt) => rates,
            _ => &self.rates,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATES: Rates = Rates {
        input: 4_000_000,
        cache_write: 5_000_000,
        cache_write_long: 8_000_000,
        cache_read: 200_000,
        output: 20_000_000,
    };

    #[test]
    fn a_cost_prices_each_kind() {
        let split = Split {
            input: 10_000,
            cache_write: 3_000,
            cache_write_long: 1_000,
            cache_read: 40_000,
            output: 15_000,
        };
        assert_eq!(split.total(), 68_000);
        let c = RATES.cost(&split);
        assert_eq!(
            (c.input, c.cache_write, c.cache_read, c.output),
            (40_000, 18_000, 8_000, 300_000)
        );
        // Half a millionth rounds up; more long writes than writes counts as all of them.
        let odd = Split {
            cache_read: 3,
            cache_write: 1,
            cache_write_long: 9,
            ..Split::default()
        };
        let c = RATES.cost(&odd);
        assert_eq!((c.cache_read, c.cache_write), (1, 8));
    }

    #[test]
    fn a_long_prompt_takes_the_higher_rates() {
        let long = Rates {
            input: 9,
            ..Rates::default()
        };
        let p = Price {
            rates: RATES,
            above: Some((200_000, long)),
        };
        assert_eq!(p.at(0), &RATES);
        assert_eq!(p.at(1), &RATES);
        assert_eq!(p.at(2), &long);
        assert_eq!(p.at(3), &long);
        let flat = Price {
            rates: RATES,
            above: None,
        };
        assert_eq!(flat.at(3), &RATES);
    }
}
