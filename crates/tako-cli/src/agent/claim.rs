//! `tako claim`, `tako claims` and `tako release`: file claims in a shared_aware worktree.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use clap::Args;
use tako_client::Client;
use tako_proto::claim::{
    Claim, ClaimParams, ClaimRow, Claims, ClaimsParams, Release, ReleaseParams,
};

/// `tako claim <glob>... [--note TEXT] [--for MINUTES]`.
#[derive(Debug, Args)]
pub(crate) struct ClaimArgs {
    /// Paths you are about to edit, relative to the repo top: `*` and `?` within a name, `**`
    /// for any depth (quote them so the shell leaves them alone).
    #[arg(required = true)]
    pub(crate) globs: Vec<String>,
    /// Why; shown to anyone who clashes with you.
    #[arg(long)]
    pub(crate) note: Option<String>,
    /// Minutes until the claim lapses (default 60, at most 1440).
    #[arg(long = "for", value_name = "MINUTES")]
    pub(crate) minutes: Option<u32>,
}

/// `tako claims`.
#[derive(Debug, Args)]
pub(crate) struct ClaimsArgs {}

/// `tako release [glob]`.
#[derive(Debug, Args)]
pub(crate) struct ReleaseArgs {
    /// The claim to release; all of yours when left out.
    pub(crate) glob: Option<String>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// One line per claim: glob, holder, time left and note.
pub(crate) fn list_text(rows: &[ClaimRow], now: i64) -> String {
    let mut out = String::new();
    for r in rows {
        let left = r.expires_at.map_or_else(
            || "no expiry".to_owned(),
            |t| {
                format!(
                    "{} min left",
                    (t.saturating_sub(now).max(0) + 59_999) / 60_000
                )
            },
        );
        let _ = write!(out, "{}  {}  {left}", r.glob, r.holder);
        if let Some(note) = &r.note {
            let _ = write!(out, "  {note}");
        }
        out.push('\n');
    }
    out
}

fn show(rows: &[ClaimRow], json: bool, empty: &str) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(rows)?);
    } else if rows.is_empty() {
        println!("{empty}");
    } else {
        print!("{}", list_text(rows, now_ms()));
    }
    Ok(())
}

pub(crate) async fn claim(client: &mut Client, a: &ClaimArgs, json: bool) -> Result<()> {
    let rows = client
        .call::<Claim>(&ClaimParams {
            globs: a.globs.clone(),
            note: a.note.clone(),
            minutes: a.minutes,
        })
        .await?;
    show(&rows, json, "no claims")
}

pub(crate) async fn claims(client: &mut Client, _a: &ClaimsArgs, json: bool) -> Result<()> {
    let rows = client.call::<Claims>(&ClaimsParams {}).await?;
    show(&rows, json, "no open claims")
}

pub(crate) async fn release(client: &mut Client, a: &ReleaseArgs, json: bool) -> Result<()> {
    let released = client
        .call::<Release>(&ReleaseParams {
            glob: a.glob.clone(),
        })
        .await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&released)?);
    } else {
        println!("released {}", released.released);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_lines() {
        let rows = [
            ClaimRow {
                glob: "src/export/**".into(),
                holder: "nova@SHOP-1.be".into(),
                note: Some("csv export".into()),
                expires_at: Some(30 * 60_000),
            },
            ClaimRow {
                glob: "README.md".into(),
                holder: "kai@SHOP-1.be".into(),
                note: None,
                expires_at: None,
            },
        ];
        assert_eq!(
            list_text(&rows, 60_000),
            "src/export/**  nova@SHOP-1.be  29 min left  csv export\n\
             README.md  kai@SHOP-1.be  no expiry\n"
        );
    }
}
