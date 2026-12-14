//! tako, the Tako command line. The user side sets Tako up from a terminal (projects,
//! workspaces, agents, config, work modes, the daemon); agent mode (`TAKO_TOKEN` set) runs
//! inside an agent's session (`whoami`, `who`). Every command takes `--json`;
//! exit codes follow the data model (2 unknown handle, 3 timeout, 4 bad token, 5 not assigned)
//! plus 1 for any other error.

mod agent;
mod user;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Set up and drive Tako from a terminal.
#[derive(Debug, Parser)]
// bin_name: help says `tako`, not `tako.exe`, on Windows.
#[command(name = "tako", bin_name = "tako", version, about)]
struct Cli {
    /// Print results as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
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
    /// Work mode templates.
    #[command(subcommand)]
    Mode(user::config::Mode),
    /// The takod daemon.
    #[command(subcommand)]
    Daemon(user::daemon::Daemon),
    /// A task's transcript: what its agents said and did.
    Log(user::log::Log),
    /// Agent mode: who this session is (handle, task, workspace, worktree mode, role).
    Whoami(agent::Whoami),
    /// Agent mode: the agents on this session's task, their workspaces and status.
    Who(agent::Who),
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
    let result = match cli.command {
        Command::Whoami(c) => agent::run(agent::AgentCommand::Whoami(c), cli.json),
        Command::Who(c) => agent::run(agent::AgentCommand::Who(c), cli.json),
        other => user::run(other, cli.json),
    };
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
