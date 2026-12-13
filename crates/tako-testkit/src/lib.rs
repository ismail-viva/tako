//! Tako test helpers: temp dirs and repos, unique socket paths, wait-for helpers.
//!
//! Empty until step 0.3 of the build plan (docs/PLAN.md).

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_wired_into_the_workspace() {
        assert_eq!(env!("CARGO_PKG_NAME"), "tako-testkit");
    }
}
