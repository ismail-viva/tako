//! takod, the Tako daemon: commands, outbox, event bus, reactors and sessions.
//!
//! Empty until step 2.1 of the build plan (docs/PLAN.md).

/// Name and version of this binary, for `--version` style output.
fn banner() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

fn main() {
    println!("{} (not built yet: step 2.1)", banner());
}

#[cfg(test)]
mod tests {
    use super::banner;

    #[test]
    fn banner_names_the_binary_and_version() {
        assert_eq!(banner(), concat!("takod ", env!("CARGO_PKG_VERSION")));
    }
}
