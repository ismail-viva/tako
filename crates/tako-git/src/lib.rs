//! Tako git support: branches, worktrees and merges.
//!
//! Empty until step 3.6 of the build plan (docs/PLAN.md).

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_wired_into_the_workspace() {
        assert_eq!(env!("CARGO_PKG_NAME"), "tako-git");
    }
}
