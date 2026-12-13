//! `keybinding`: a key sequence bound to a command.

use tako_core::ids::KeybindingId;
use tako_core::status::KeyContext;

use super::table_row;

table_row! {
    /// One binding, unique per context and keys.
    Keybinding = "keybinding", id KeybindingId {
        /// Where it applies.
        context: KeyContext,
        /// Key sequence.
        keys: String,
        /// Command name.
        command: String,
        /// Command arguments as JSON.
        args_json: Option<String>,
        /// Shipped with Tako.
        is_builtin: bool,
        /// Turned off by the user.
        disabled: bool,
    }
}
