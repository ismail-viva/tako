//! `tako send`, `ask`, `inbox`, `ack` and `reply`: messages between agents and you.

use std::fmt::Write as _;
use std::io::Read as _;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use clap::Args;
use tako_client::{Client, ClientError};
use tako_proto::agent::{
    Ack, AckParams, Answers, AnswersParams, Inbox, InboxItem, InboxParams, Reply, ReplyParams,
    Send, SendParams, Sent,
};
use tako_proto::rpc::{ErrorCode, ErrorObject};

/// How often `ask --wait` looks for an answer.
const POLL: Duration = Duration::from_millis(500);

/// `tako send <to> <text>`.
#[derive(Debug, Args)]
pub(crate) struct SendArgs {
    /// A handle (vega@SHOP-42.fe), @code, @task, @workspace:be, @lead or @user.
    pub(crate) to: String,
    /// The message; `-` reads it from stdin.
    #[arg(required = true, num_args = 1..)]
    pub(crate) text: Vec<String>,
    /// Interrupt the recipient now instead of waiting for its idle prompt.
    #[arg(long)]
    pub(crate) urgent: bool,
}

/// `tako ask <to> <text> [--wait SECS]`.
#[derive(Debug, Args)]
pub(crate) struct AskArgs {
    #[command(flatten)]
    pub(crate) message: SendArgs,
    /// Wait this many seconds for the first reply and print it (exit 3 on timeout).
    #[arg(long, value_name = "SECS")]
    pub(crate) wait: Option<u64>,
}

/// `tako inbox [message] [--all]`.
#[derive(Debug, Args)]
pub(crate) struct InboxArgs {
    /// Show this message in full, like m81.
    pub(crate) message: Option<String>,
    /// Include messages already read.
    #[arg(long)]
    pub(crate) all: bool,
}

/// `tako ack <message>...`.
#[derive(Debug, Args)]
pub(crate) struct AckArgs {
    /// Messages to mark read, like m81.
    #[arg(required = true, num_args = 1..)]
    pub(crate) messages: Vec<String>,
}

/// `tako reply <message> <text>`.
#[derive(Debug, Args)]
pub(crate) struct ReplyArgs {
    /// The message answered, like m81.
    pub(crate) message: String,
    /// The reply; `-` reads it from stdin.
    #[arg(required = true, num_args = 1..)]
    pub(crate) text: Vec<String>,
    /// Interrupt the recipient now.
    #[arg(long)]
    pub(crate) urgent: bool,
}

pub(crate) fn body(text: &[String]) -> Result<String> {
    if text == ["-"] {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .context("reading the message from stdin")?;
        Ok(s)
    } else {
        Ok(text.join(" "))
    }
}

fn print_sent(sent: &Sent, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(sent)?);
    } else {
        println!("sent {} to {}", sent.message, sent.to.join(", "));
    }
    Ok(())
}

async fn send_one(client: &mut Client, a: &SendArgs) -> Result<Sent> {
    let params = SendParams {
        to: a.to.clone(),
        body: body(&a.text)?,
        urgent: a.urgent,
    };
    Ok(client.call::<Send>(&params).await?)
}

pub(crate) async fn send(client: &mut Client, a: &SendArgs, json: bool) -> Result<()> {
    let sent = send_one(client, a).await?;
    print_sent(&sent, json)
}

pub(crate) async fn ask(client: &mut Client, a: &AskArgs, json: bool) -> Result<()> {
    let sent = send_one(client, &a.message).await?;
    let Some(secs) = a.wait else {
        return print_sent(&sent, json);
    };
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let answers = client
            .call::<Answers>(&AnswersParams {
                message: sent.message.clone(),
            })
            .await?;
        if let Some(first) = answers.first() {
            return print_items(std::slice::from_ref(first), true, json);
        }
        if Instant::now() >= deadline {
            let e = ErrorObject::new(
                ErrorCode::AskTimeout,
                format!("no reply to {} after {secs} s", sent.message),
            );
            return Err(ClientError::Rpc(e).into());
        }
        tokio::time::sleep(POLL).await;
    }
}

pub(crate) async fn inbox(client: &mut Client, a: &InboxArgs, json: bool) -> Result<()> {
    let items = client
        .call::<Inbox>(&InboxParams {
            all: a.all,
            message: a.message.clone(),
        })
        .await?;
    print_items(&items, a.message.is_some(), json)
}

pub(crate) async fn ack(client: &mut Client, a: &AckArgs, json: bool) -> Result<()> {
    let n = client
        .call::<Ack>(&AckParams {
            messages: a.messages.clone(),
        })
        .await?;
    if json {
        println!("{n}");
    } else {
        println!("marked {n} read");
    }
    Ok(())
}

pub(crate) async fn reply(client: &mut Client, a: &ReplyArgs, json: bool) -> Result<()> {
    let sent = client
        .call::<Reply>(&ReplyParams {
            message: a.message.clone(),
            body: body(&a.text)?,
            urgent: a.urgent,
        })
        .await?;
    print_sent(&sent, json)
}

fn print_items(items: &[InboxItem], full: bool, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(items)?);
    } else {
        print!("{}", items_text(items, full));
    }
    Ok(())
}

fn items_text(items: &[InboxItem], full: bool) -> String {
    if items.is_empty() {
        return "no messages\n".into();
    }
    let mut out = String::new();
    for i in items {
        let lane = if i.priority == "urgent" {
            " urgent"
        } else {
            ""
        };
        let answer = i
            .reply_to
            .as_ref()
            .map(|r| format!(" (reply to {r})"))
            .unwrap_or_default();
        if full {
            let _ = writeln!(
                out,
                "{}{lane} from {} [{}]{answer}\n{}",
                i.message,
                i.from,
                i.state,
                i.body.trim_end()
            );
        } else {
            let first = i.body.lines().next().unwrap_or_default();
            let more = if i.body.trim_end().lines().count() > 1 {
                " …"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "{}{lane}  from {}  [{}]{answer}  {first}{more}",
                i.message, i.from, i.state
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_lines_and_full_messages() {
        let item = InboxItem {
            message: "m81".into(),
            from: "vega@SHOP-42.fe".into(),
            priority: "urgent".into(),
            sent_at: 0,
            state: "delivered".into(),
            reply_to: Some("m80".into()),
            body: "Stop editing auth.rs\nI'm on it.\n".into(),
        };
        assert_eq!(
            items_text(std::slice::from_ref(&item), false),
            "m81 urgent  from vega@SHOP-42.fe  [delivered] (reply to m80)  Stop editing auth.rs …\n"
        );
        assert_eq!(
            items_text(&[item], true),
            "m81 urgent from vega@SHOP-42.fe [delivered] (reply to m80)\nStop editing auth.rs\nI'm on it.\n"
        );
        assert_eq!(items_text(&[], false), "no messages\n");
    }
}
