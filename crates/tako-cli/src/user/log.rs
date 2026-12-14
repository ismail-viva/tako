//! `tako log`: a task's (or one session's) transcript, filtered like Watch mode, and `-f` to
//! keep printing new entries.

use anyhow::Result;
use clap::Args;
use tako_proto::methods::{Subscribe, SubscribeParams, topics};
use tako_proto::transcript::{Item, QueryParams, TranscriptQuery};

use super::connect;

/// `tako log <task>`.
#[derive(Debug, Args)]
pub(crate) struct Log {
    /// The task's key (e.g. `SHOP-42`) or id.
    task: Option<String>,
    /// Only this agent's sessions (its code name).
    #[arg(long)]
    agent: Option<String>,
    /// One session by id, in place of a task.
    #[arg(long, conflicts_with_all = ["task", "agent"])]
    session: Option<String>,
    /// Only these kinds (repeat), e.g. `tool_call`.
    #[arg(long = "kind")]
    kinds: Vec<String>,
    /// Only this tool.
    #[arg(long)]
    tool: Option<String>,
    /// Only entries about files under this path.
    #[arg(long)]
    path: Option<String>,
    /// Full-text search.
    #[arg(long)]
    search: Option<String>,
    /// How many of the newest entries.
    #[arg(long, default_value_t = 200)]
    limit: u32,
    /// Print each entry's full content.
    #[arg(long)]
    full: bool,
    /// Keep printing new entries.
    #[arg(short, long)]
    follow: bool,
}

pub(crate) async fn log(args: Log, json: bool) -> Result<()> {
    if args.task.is_none() && args.session.is_none() {
        anyhow::bail!("name a task, or a session with --session");
    }
    let mut client = connect().await?;
    let mut params = QueryParams {
        session: args.session,
        task: args.task,
        agent: args.agent,
        kinds: args.kinds,
        tool: args.tool,
        path: args.path,
        search: args.search,
        after: None,
        limit: Some(args.limit),
        bodies: args.full || json,
    };
    if args.follow {
        // Subscribe first, so nothing stored between the query and the subscription is missed.
        client
            .call::<Subscribe>(&SubscribeParams {
                topic: topics::TRANSCRIPT.into(),
                ..SubscribeParams::default()
            })
            .await?;
    }
    loop {
        let result = client.call::<TranscriptQuery>(&params).await?;
        for item in &result.entries {
            print_item(item, json, args.full)?;
        }
        if let Some(last) = result.entries.last() {
            params.after = Some(last.id.clone());
        }
        if !args.follow {
            if result.entries.is_empty() && !json {
                println!("no transcript entries");
            }
            return Ok(());
        }
        // Wait for any session's new entries; the next query picks out this one's.
        client.next_event().await?;
    }
}

fn print_item(item: &Item, json: bool, full: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(item)?);
        return Ok(());
    }
    println!(
        "#{} {} {:<14} {}",
        item.seq,
        clock(item.ts),
        item.kind,
        item.summary
    );
    if full && let Some(body) = &item.body {
        for line in body.lines() {
            println!("    {line}");
        }
    }
    Ok(())
}

/// `HH:MM:SS` in UTC from unix ms.
fn clock(ms: i64) -> String {
    let secs = ms.div_euclid(1000).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn clock_is_utc_time_of_day() {
        assert_eq!(clock(1_797_240_967_123), "09:36:07");
        assert_eq!(clock(0), "00:00:00");
    }
}
