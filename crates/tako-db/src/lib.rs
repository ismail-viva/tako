//! Tako storage: SQLite schema, migrations, repositories and seeds.
//!
//! Empty until step 1.3 of the build plan (docs/PLAN.md).

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_wired_into_the_workspace() {
        assert_eq!(env!("CARGO_PKG_NAME"), "tako-db");
    }
}
