//! Tako desktop app, built with GPUI: one window over takod, which it starts if it isn't
//! running.
//!
//! `tako-app --first-frame` prints the time to the first frame and quits (the cold-start
//! check); `--version` prints the version. A `tako://` link (or a jump list's `--dock-action N`)
//! opens where it points, in the running app when there is one.

mod activity;
mod agents;
mod app;
mod archive;
#[allow(
    dead_code,
    reason = "the kit's API is for the screens from step 6.3 on"
)]
mod components;
mod confirm;
mod connection;
mod dashboard;
mod detail;
mod editor;
mod glass;
mod inbox;
mod keys;
mod needs;
mod new_task;
#[cfg(test)]
mod perf;
mod picker;
mod platform;
mod projects;
mod refs;
mod rewrite;
mod selection;
mod session_tabs;
mod settings;
mod shell;
mod store;
mod tasks;
mod terminal;
#[allow(
    dead_code,
    reason = "the theme API is for the screens from step 6.3 on"
)]
mod theme;
mod usage;
mod watch;
mod workflow_graph;
mod workflow_handoffs;
mod workflows;

use std::time::Instant;

/// Name and version of this binary, for `--version` style output.
fn banner() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

fn main() {
    let started = Instant::now();
    let mut first_frame = false;
    let mut link = None;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        i += 1;
        if let Some(l) = platform::link_arg(arg, args.get(i).map(String::as_str)) {
            if arg == "--dock-action" {
                i += 1;
            }
            link = Some(l);
            continue;
        }
        match arg.as_str() {
            "--version" | "-V" => {
                println!("{}", banner());
                return;
            }
            "--first-frame" => first_frame = true,
            // Run by Tako itself, in a terminal window: the editor for a text field.
            editor::run::HELPER_ARG => {
                let dir = args.get(i).cloned().unwrap_or_default();
                std::process::exit(editor::run::help(std::path::Path::new(&dir)));
            }
            other => {
                eprintln!("tako-app: unknown argument {other:?}");
                std::process::exit(2);
            }
        }
    }
    app::run(started, first_frame, link);
}

#[cfg(test)]
mod tests {
    use super::banner;

    #[test]
    fn banner_names_the_binary_and_version() {
        assert_eq!(banner(), concat!("tako-app ", env!("CARGO_PKG_VERSION")));
    }
}
