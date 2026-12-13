//! Tako configuration: settings schema, keybindings, themes, templates and TOML import and export.
//!
//! Empty until step 1.7 of the build plan (docs/PLAN.md).

#[cfg(test)]
mod tests {
    #[test]
    fn crate_is_wired_into_the_workspace() {
        assert_eq!(env!("CARGO_PKG_NAME"), "tako-config");
    }
}
