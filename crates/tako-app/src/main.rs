//! Tako desktop app, built with GPUI.
//!
//! Empty until step 6.1 of the build plan (docs/PLAN.md).

/// Name and version of this binary, for `--version` style output.
fn banner() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

fn main() {
    println!("{} (not built yet: step 6.1)", banner());
}

#[cfg(test)]
mod tests {
    use super::banner;

    #[test]
    fn banner_names_the_binary_and_version() {
        assert_eq!(banner(), concat!("tako-app ", env!("CARGO_PKG_VERSION")));
    }
}
