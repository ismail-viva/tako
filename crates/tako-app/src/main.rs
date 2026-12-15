//! Tako desktop app, built with GPUI: one window over takod, which it starts if it isn't
//! running.
//!
//! `tako-app --first-frame` prints the time to the first frame and quits (the cold-start
//! check); `--version` prints the version.

mod app;
mod connection;
mod store;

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
