//! `theme`: a named set of color tokens.

use tako_core::ids::ThemeId;
use tako_core::status::ThemeBase;

use super::table_row;

table_row! {
    /// One theme.
    Theme = "theme", id ThemeId {
        /// Unique name.
        name: String,
        /// Dark or light.
        base: ThemeBase,
        /// JSON object of tokens.
        tokens_json: String,
        /// Shipped with Tako.
        is_builtin: bool,
    }
}
