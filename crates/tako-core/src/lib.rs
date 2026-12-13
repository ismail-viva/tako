//! Tako core types: ids, enums, handles, state machines and ranking (pure, no IO).
//!
//! Empty until step 1.1 of the build plan (docs/PLAN.md).

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_wired_into_the_workspace() {
        assert_eq!(env!("CARGO_PKG_NAME"), "tako-core");
    }
}
