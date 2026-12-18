//! `workspace`: a repository folder inside a project.

use tako_core::ShortCode;
use tako_core::ids::{ProjectId, WorkspaceId};
use tako_core::status::WorkspaceStatus;

use super::table_row;

table_row! {
    /// One workspace (deleted with its project).
    Workspace = "workspace", id WorkspaceId {
        /// Owning project.
        project_id: ProjectId,
        /// Display name.
        name: String,
        /// Short code, unique within the project.
        short_code: ShortCode,
        /// Color as `#RRGGBB`.
        color: String,
        /// Description.
        description: String,
        /// Folder path, unique within the project.
        path: String,
        /// Default branch.
        default_branch: String,
        /// Remote URL.
        remote_url: Option<String>,
        /// Whether the folder is in use.
        status: WorkspaceStatus,
    }
}
