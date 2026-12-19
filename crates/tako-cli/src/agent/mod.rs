//! Agent mode: the commands an agent runs from inside its session. They need `TAKO_TOKEN`
//! (the daemon sets it, with `TAKO_SOCKET`), never start takod, and the daemon checks the
//! agent's permissions on every call.

pub(crate) mod check;
pub(crate) mod claim;
pub(crate) mod identity;
pub(crate) mod intake;
pub(crate) mod plan;
pub(crate) mod stage;
pub(crate) mod talk;
pub(crate) mod work;

use anyhow::{Result, bail};
use clap::Args;
use tako_client::Client;

/// `tako whoami`.
#[derive(Debug, Args)]
pub(crate) struct Whoami {}

/// `tako who [--all]`.
#[derive(Debug, Args)]
pub(crate) struct Who {
    /// Include agents whose assignment on the task has ended.
    #[arg(long)]
    pub(crate) all: bool,
}

/// An agent-mode command.
#[derive(Debug)]
pub(crate) enum AgentCommand {
    Whoami(Whoami),
    Who(Who),
    Send(talk::SendArgs),
    Ask(talk::AskArgs),
    Inbox(talk::InboxArgs),
    Ack(talk::AckArgs),
    Reply(talk::ReplyArgs),
    Task(plan::TaskCmd),
    Work(work::WorkCmd),
    Stage(stage::StageCmd),
    Intake(intake::IntakeCmd),
    Assign(plan::AssignArgs),
    Unassign(plan::UnassignArgs),
    Note(plan::NoteArgs),
    Status(plan::TextArgs),
    Done(plan::TextArgs),
    Claim(claim::ClaimArgs),
    Claims(claim::ClaimsArgs),
    Release(claim::ReleaseArgs),
    Check(check::CheckCmd),
    Approval(check::ApprovalCmd),
}

pub(crate) fn run(command: AgentCommand, json: bool) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    runtime.block_on(async {
        let mut client = connect().await?;
        match command {
            AgentCommand::Whoami(_) => identity::whoami(&mut client, json).await,
            AgentCommand::Who(w) => identity::who(&mut client, w.all, json).await,
            AgentCommand::Send(a) => talk::send(&mut client, &a, json).await,
            AgentCommand::Ask(a) => talk::ask(&mut client, &a, json).await,
            AgentCommand::Inbox(a) => talk::inbox(&mut client, &a, json).await,
            AgentCommand::Ack(a) => talk::ack(&mut client, &a, json).await,
            AgentCommand::Reply(a) => talk::reply(&mut client, &a, json).await,
            AgentCommand::Task(c) => plan::task(&mut client, &c, json).await,
            AgentCommand::Work(c) => work::run(&mut client, &c, json).await,
            AgentCommand::Stage(c) => stage::run(&mut client, &c, json).await,
            AgentCommand::Intake(c) => intake::run(&mut client, &c, json).await,
            AgentCommand::Assign(a) => plan::assign(&mut client, &a, json).await,
            AgentCommand::Unassign(a) => plan::unassign(&mut client, &a, json).await,
            AgentCommand::Note(a) => plan::note(&mut client, &a, json).await,
            AgentCommand::Status(a) => plan::status(&mut client, &a, json).await,
            AgentCommand::Done(a) => plan::done(&mut client, &a, json).await,
            AgentCommand::Claim(a) => claim::claim(&mut client, &a, json).await,
            AgentCommand::Claims(a) => claim::claims(&mut client, &a, json).await,
            AgentCommand::Release(a) => claim::release(&mut client, &a, json).await,
            AgentCommand::Check(c) => check::check(&mut client, &c, json).await,
            AgentCommand::Approval(c) => check::approval(&mut client, &c, json).await,
        }
    })
}

/// A connection proven by `TAKO_TOKEN`; never starts takod.
async fn connect() -> Result<Client> {
    if std::env::var_os("TAKO_TOKEN").is_none_or(|t| t.is_empty()) {
        bail!("this command runs inside an agent session: TAKO_TOKEN is not set");
    }
    crate::user::connect().await
}
