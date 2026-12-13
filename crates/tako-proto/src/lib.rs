//! Tako JSON-RPC methods and types shared by the daemon, CLI and app.
//!
//! Empty until step 2.2 of the build plan (docs/PLAN.md).

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_wired_into_the_workspace() {
        assert_eq!(env!("CARGO_PKG_NAME"), "tako-proto");
    }
}
