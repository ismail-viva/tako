//! tako, the Tako command line. Alone it opens the app. With a command, the user side sets Tako
//! up from a terminal (projects, workspaces, agents, config, the daemon); agent mode
//! (`TAKO_TOKEN` set) runs inside an agent's session (`whoami`, `who`, `send`, `ask`, `inbox`, `ack`, `reply`, `task`,
//! `work`, `assign`, `unassign`, `note`, `status`, `done`). Every command takes `--json`;
//! exit codes follow the data model (2 unknown handle, 3 timeout, 4 bad token, 5 not assigned)
//! plus 1 for any other error.

mod agent;
mod user;

use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory as _, Parser, Subcommand};

/// `tako` alone opens the app. With a command it sets up and drives Tako from a terminal.
#[derive(Debug, Parser)]
// bin_name: help says `tako`, not `tako.exe`, on Windows.
#[command(name = "tako", bin_name = "tako", version)]
struct Cli {
    /// Print results as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Projects.
    #[command(subcommand)]
    Project(user::setup::Project),
    /// Workspaces (git repos) of a project.
    #[command(subcommand)]
    Workspace(user::setup::Workspace),
    /// Agents.
    #[command(subcommand)]
    Agent(user::setup::Agent),
    /// Settings, and the config file (export and import).
    #[command(subcommand)]
    Config(user::config::Config),
    /// The takod daemon.
    #[command(subcommand)]
    Daemon(user::daemon::Daemon),
    /// A task's transcript: what its agents said and did.
    Log(user::log::Log),
    /// Agent mode: who this session is (handle, task, workspace, worktree mode, role).
    Whoami(agent::Whoami),
    /// Agent mode: the agents on this session's task, their workspaces and status.
    Who(agent::Who),
    /// Agent mode: send a message (to a handle, @code, @task, @workspace:be, @lead or @user).
    Send(agent::talk::SendArgs),
    /// Agent mode: send a question, and with --wait print the first reply (exit 3 on timeout).
    Ask(agent::talk::AskArgs),
    /// Agent mode: your unread messages, or one in full.
    Inbox(agent::talk::InboxArgs),
    /// Agent mode: mark messages read.
    Ack(agent::talk::AckArgs),
    /// Agent mode: answer a message (it goes to its sender and is marked read).
    Reply(agent::talk::ReplyArgs),
    /// You: make a new task from a goal.
    #[command(subcommand)]
    Task(agent::plan::TaskCmd),
    /// You: answer what a task asks: start it, approve its plan or merge, or try a stuck one
    /// again; with --changes send it back, with --reject turn it down.
    Approve(user::decide::Approve),
    /// You: try a stuck task again where it stopped.
    Retry(user::decide::Key),
    /// You: stop a task's agents and take it off the board; its branches stay.
    Cancel(user::decide::Key),
    /// Agent mode: finish or fail the workflow stage your session is running; you: approve or
    /// reject a stage that waits for you.
    #[command(subcommand)]
    Stage(agent::stage::StageCmd),
    /// Agent mode: submit the structured intake proposal for your task.
    #[command(subcommand)]
    Intake(agent::intake::IntakeCmd),
    /// Agent mode: add a note, decision or feedback to your task.
    Note(agent::plan::NoteArgs),
    /// Agent mode: a one-line progress note shown in the app.
    Status(agent::plan::TextArgs),
    /// Agent mode: your part is finished; your session is completed.
    Done(agent::plan::TextArgs),
    /// Agent mode: record a check result (pass or fail) on your task.
    #[command(subcommand)]
    Check(agent::check::CheckCmd),
    /// Agent mode: ask for a decision (clarify, plan, work, blocker).
    #[command(subcommand)]
    Approval(agent::check::ApprovalCmd),
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            let _printed = e.print();
            // Usage errors exit 1: 2 means an unknown handle here.
            return ExitCode::from(u8::from(e.use_stderr()));
        }
    };
    let Some(command) = cli.command else {
        return without_command();
    };
    let result = match command {
        Command::Whoami(c) => agent::run(agent::AgentCommand::Whoami(c), cli.json),
        Command::Who(c) => agent::run(agent::AgentCommand::Who(c), cli.json),
        Command::Send(c) => agent::run(agent::AgentCommand::Send(c), cli.json),
        Command::Ask(c) => agent::run(agent::AgentCommand::Ask(c), cli.json),
        Command::Inbox(c) => agent::run(agent::AgentCommand::Inbox(c), cli.json),
        Command::Ack(c) => agent::run(agent::AgentCommand::Ack(c), cli.json),
        Command::Reply(c) => agent::run(agent::AgentCommand::Reply(c), cli.json),
        Command::Task(agent::plan::TaskCmd::New(a)) => user::task_new(&a, cli.json),
        Command::Task(agent::plan::TaskCmd::Rewrite(a)) => user::task_rewrite(&a, cli.json),
        Command::Stage(
            agent::stage::StageCmd::Approve(ref a) | agent::stage::StageCmd::Reject(ref a),
        ) => user::stage_decide(
            matches!(command, Command::Stage(agent::stage::StageCmd::Approve(_))),
            a,
            cli.json,
        ),
        Command::Stage(c) => agent::run(agent::AgentCommand::Stage(c), cli.json),
        Command::Intake(c) => agent::run(agent::AgentCommand::Intake(c), cli.json),
        Command::Note(c) => agent::run(agent::AgentCommand::Note(c), cli.json),
        Command::Status(c) => agent::run(agent::AgentCommand::Status(c), cli.json),
        Command::Done(c) => agent::run(agent::AgentCommand::Done(c), cli.json),
        Command::Check(c) => agent::run(agent::AgentCommand::Check(c), cli.json),
        Command::Approval(c) => agent::run(agent::AgentCommand::Approval(c), cli.json),
        Command::Approve(a) => user::decide::approve(&a, cli.json),
        Command::Retry(a) => user::decide::retry(&a, cli.json),
        Command::Cancel(a) => user::decide::cancel(&a, cli.json),
        other => user::run(other, cli.json),
    };
    exit(result)
}

/// Prints what went wrong, and the exit code for it.
fn exit(result: anyhow::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tako: {e:#}");
            let code = e
                .downcast_ref::<tako_client::ClientError>()
                .map_or(1, tako_client::ClientError::exit_code);
            ExitCode::from(code)
        }
    }
}

/// `tako` alone opens the app. An agent's session gets the commands instead, so an agent that
/// tries `tako` never puts a window in front of you; and an option with no command, such as
/// `tako --json`, is a mistake.
fn without_command() -> ExitCode {
    let mut cli = Cli::command();
    if std::env::args_os().len() > 1 {
        let missing = "say which command: `tako --help` lists them, and `tako` alone opens the app";
        let _printed = cli.error(ErrorKind::MissingSubcommand, missing).print();
        return ExitCode::FAILURE;
    }
    if in_agent_session() {
        eprintln!("{}", cli.render_help());
        return ExitCode::FAILURE;
    }
    exit(user::open_app())
}

/// Whether an agent's session runs this: takod gives it these.
fn in_agent_session() -> bool {
    ["TAKO_TOKEN", "TAKO_SESSION_ID"]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::Cli;

    /// Clap's own checks over every subcommand, e.g. an argument named like a global flag
    /// (step 13.1 found `tako intake submit` panicking on its `json` argument).
    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    /// Every `tako ...` command the app's source names exists (the app told people to run
    /// commands that never were, such as `tako task create`).
    #[test]
    fn the_app_names_only_real_commands() {
        fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tako-app/src");
        let mut files = Vec::new();
        sources(&app, &mut files);
        let cli = Cli::command();
        let mut seen = 0;
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            for named in text.split("`tako ").skip(1) {
                // The words up to the closing backtick; an argument ends the command's name.
                let words: Vec<&str> = named
                    .split('`')
                    .next()
                    .unwrap_or_default()
                    .split(' ')
                    .take_while(|w| {
                        !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                    })
                    .collect();
                let mut at = &cli;
                for word in words {
                    if at.get_subcommands().next().is_none() {
                        break;
                    }
                    at = at.find_subcommand(word).unwrap_or_else(|| {
                        panic!(
                            "{} names `tako ... {word}`, which isn't a command",
                            file.display()
                        )
                    });
                    seen += 1;
                }
            }
        }
        assert!(
            seen > 0,
            "the app names no command: has the check lost its files?"
        );
    }
}
