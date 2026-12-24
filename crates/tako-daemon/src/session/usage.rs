//! Answers `usage.report` (step 7.14): the database's sums, with each model's tokens priced by
//! your prices (the `usage.model_prices` setting) or the built-in ones.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use rusqlite::Connection;
use serde_json::Value;
use tako_config::{lookup, prices};
use tako_core::tokens::{Price, Rates};
use tako_db::repo::usage::{self as db, Used, Window};
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tako_proto::usage::{
    Before, Bucket, Kinds, MAX_BUCKETS, ModelPrice, ModelUsage, PriceSource, Report, ReportParams,
    SessionUsage, Spend, StageRun, Totals,
};

use crate::command;

/// Your prices over the built-in ones.
struct Prices(BTreeMap<String, Price>);

impl Prices {
    fn read(conn: &Connection) -> anyhow::Result<Self> {
        let value = lookup::get(conn, prices::SETTING, lookup::Context::default())?.value;
        // Checked when it was set; one an older Tako can't read counts as none.
        Ok(Self(prices::yours(&value).unwrap_or_default()))
    }

    fn of(&self, model: &str) -> Option<&Price> {
        self.0.get(model).or_else(|| prices::built_in(model))
    }

    fn row(&self, model: &str) -> ModelPrice {
        let price = self.of(model);
        ModelPrice {
            model: model.to_owned(),
            source: match price {
                None => PriceSource::Missing,
                Some(_) if self.0.contains_key(model) => PriceSource::Yours,
                Some(_) => PriceSource::BuiltIn,
            },
            price: price.map(|p| dollars(&p.rates)),
            built_in: prices::built_in(model).map(|p| dollars(&p.rates)),
            more_above: price.and_then(|p| p.above).map(|(prompt, _)| prompt),
        }
    }

    fn spend(&self, u: &Used) -> Spend {
        let mut spend = Spend {
            tokens: u.tokens,
            ..Spend::default()
        };
        let Some(split) = &u.split else {
            return spend;
        };
        spend.kinds = Kinds {
            input: split.input,
            cache_write: split.cache_write,
            cache_read: split.cache_read,
            output: split.output,
        };
        if let Some(price) = u.model.as_deref().and_then(|m| self.of(m)) {
            let c = price.at(u.band).cost(split);
            spend.priced = u.tokens;
            spend.cost = Kinds {
                input: c.input,
                cache_write: c.cache_write,
                cache_read: c.cache_read,
                output: c.output,
            };
        }
        spend
    }
}

fn dollars(r: &Rates) -> Kinds {
    Kinds {
        input: r.input,
        cache_write: r.cache_write,
        cache_read: r.cache_read,
        output: r.output,
    }
}

/// Answers `usage.report`.
pub(crate) fn report(db: &Mutex<Connection>, params: ReportParams) -> Result<Value, ErrorObject> {
    let bad = |m: &str| Err(ErrorObject::new(ErrorCode::InvalidParams, m.to_owned()));
    let Some(len) = params.to.checked_sub(params.from).filter(|l| *l > 0) else {
        return bad("to must be after from");
    };
    if params.bucket_ms < 1 || (len - 1) / params.bucket_ms >= MAX_BUCKETS {
        return bad("bucket_ms must cut the range into 1 to 400 buckets");
    }
    let Some(before) = params.from.checked_sub(len) else {
        return bad("from is too early");
    };
    let now = crate::lifecycle::now().as_millis();
    let internal = |e: anyhow::Error| ErrorObject::new(ErrorCode::Internal, e.to_string());
    let report = {
        let conn = command::lock(db);
        read(&conn, params, before, now).map_err(internal)?
    };
    serde_json::to_value(report).map_err(|e| internal(e.into()))
}

fn read(conn: &Connection, p: ReportParams, before: i64, now: i64) -> anyhow::Result<Report> {
    let window = Window {
        from: p.from,
        to: p.to,
        bucket_ms: p.bucket_ms,
        now,
    };
    let mut out = Report {
        params: p,
        sessions: Vec::new(),
        runs: Vec::new(),
        prices: Vec::new(),
        before: Before::default(),
    };
    if !p.detail {
        out.sessions = sessions(conn, window, None)?;
        return Ok(out);
    }
    let prices = Prices::read(conn)?;
    out.sessions = sessions(conn, window, Some(&prices))?;
    out.runs = runs(conn, window, &prices)?;
    let earlier = Window {
        from: before,
        to: p.from,
        ..window
    };
    let until = before + now.clamp(p.from, p.to) - p.from;
    out.before = Before {
        sessions: sessions(conn, earlier, Some(&prices))?,
        so_far: if until > before {
            let part = Window {
                to: until,
                bucket_ms: until - before,
                ..earlier
            };
            sessions(conn, part, Some(&prices))?
        } else {
            Vec::new()
        },
        until,
        runs: runs(conn, earlier, &prices)?,
    };
    let names: BTreeSet<&str> = out
        .sessions
        .iter()
        .chain(&out.before.sessions)
        .flat_map(|s| &s.models)
        .filter_map(|m| m.model.as_deref())
        .chain(prices.0.keys().map(String::as_str))
        .collect();
    let rows = names.into_iter().map(|m| prices.row(m)).collect();
    out.prices = rows;
    Ok(out)
}

/// The sessions of `w`, with their models when there are `prices` for them.
fn sessions(
    conn: &Connection,
    w: Window,
    prices: Option<&Prices>,
) -> anyhow::Result<Vec<SessionUsage>> {
    let mut models: BTreeMap<String, Vec<ModelUsage>> = BTreeMap::new();
    if let Some(prices) = prices {
        // In order of session, model and bucket, so what belongs together follows on.
        for (session, at, used) in db::used(conn, w)? {
            let spend = prices.spend(&used);
            let of = models.entry(session).or_default();
            if of.last().is_none_or(|m| m.model != used.model) {
                of.push(ModelUsage {
                    model: used.model,
                    buckets: Vec::new(),
                });
            }
            let Some(m) = of.last_mut() else { continue };
            match m.buckets.last_mut() {
                Some((last, sum)) if *last == at => sum.add(&spend),
                _ => m.buckets.push((at, spend)),
            }
        }
    }
    let rows = db::report(conn, w)?;
    Ok(rows
        .into_iter()
        .map(|r| SessionUsage {
            totals: totals(&r.totals),
            buckets: r
                .buckets
                .iter()
                .map(|(at, t)| Bucket {
                    at: *at,
                    totals: totals(t),
                })
                .collect(),
            models: models.remove(&r.session).unwrap_or_default(),
            session: r.session,
            handle: r.handle,
            project: r.project,
            workspace: r.workspace,
            task: r.task,
            agent: r.agent,
            cli: r.cli,
        })
        .collect())
}

fn totals(t: &db::Totals) -> Totals {
    Totals {
        tokens: t.tokens,
        entries: t.entries,
        running_ms: t.running_ms,
        waiting_ms: t.waiting_ms,
        idle_ms: t.idle_ms,
    }
}

fn runs(conn: &Connection, w: Window, prices: &Prices) -> anyhow::Result<Vec<StageRun>> {
    let rows = db::stage_runs(conn, w)?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let mut spend = Spend::default();
            let mut by: BTreeMap<Option<String>, i64> = BTreeMap::new();
            for u in &r.used {
                spend.add(&prices.spend(u));
                *by.entry(u.model.clone()).or_default() += u.tokens;
            }
            let most = by.into_iter().max_by_key(|(_, tokens)| *tokens);
            StageRun {
                session: r.session,
                project: r.project,
                workspace: r.workspace,
                task: r.task,
                agent: r.agent,
                cli: r.cli,
                stage: r.stage,
                attempt: r.attempt,
                status: r.status,
                started_at: r.started_at,
                finished_at: r.finished_at,
                model: most.and_then(|(model, _)| model),
                spend,
            }
        })
        .collect())
}
