//! Tako desktop app, built with GPUI: one window over takod, which it starts if it isn't
//! running.
//!
//! `tako-app --first-frame` prints the time to the first frame and quits (the cold-start
//! check); `--gallery` opens the hidden component gallery; `--version` prints the version.

mod activity;
mod agents;
mod app;
#[allow(
    dead_code,
    reason = "the kit's API is for the screens from step 6.3 on"
)]
mod components;
mod connection;
mod dashboard;
mod detail;
mod gallery;
mod keys;
mod needs;
mod new_task;
mod projects;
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

use std::time::Instant;

/// Name and version of this binary, for `--version` style output.
fn banner() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

fn main() {
    let started = Instant::now();
    let mut first_frame = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("{}", banner());
                return;
            }
            "--first-frame" => first_frame = true,
            "--gallery" => {
                gallery::run();
                return;
            }
            other => {
                eprintln!("tako-app: unknown argument {other:?}");
                std::process::exit(2);
            }
        }
    }
    app::run(started, first_frame);
}

#[cfg(test)]
mod tests {
    use super::banner;

    #[test]
    fn banner_names_the_binary_and_version() {
        assert_eq!(banner(), concat!("tako-app ", env!("CARGO_PKG_VERSION")));
    }
}
