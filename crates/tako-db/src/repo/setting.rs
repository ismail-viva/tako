//! `setting`: one key's JSON value at a scope.

use tako_core::ids::SettingId;
use tako_core::status::SettingScope;

use super::table_row;

table_row! {
    /// One setting. `scope_id` is empty for global and the owner's id otherwise.
    Setting = "setting", id SettingId {
        /// Where it applies.
        scope: SettingScope,
        /// The project, workspace or agent id; empty for global.
        scope_id: String,
        /// Key.
        key: String,
        /// Value as JSON.
        value_json: String,
    }
}
