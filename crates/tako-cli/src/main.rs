//! tako, the Tako command line for users and agents.
//!
//! Empty until step 2.6 of the build plan (docs/PLAN.md).

/// Name and version of this binary, for `--version` style output.
fn banner() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

fn main() {
    println!("{} (not built yet: step 2.6)", banner());
}

#[cfg(test)]
mod tests {
    use super::banner;

    #[test]
    fn banner_names_the_binary_and_version() {
        assert_eq!(banner(), concat!("tako ", env!("CARGO_PKG_VERSION")));
    }
}
