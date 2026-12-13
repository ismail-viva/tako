//! `project_role_default`: which agents fill a role by default.

use tako_core::ids::{AgentId, ProjectId, ProjectRoleDefaultId, WorkspaceId};
use tako_core::status::ProjectRole;

use super::table_row;

table_row! {
    /// One default agent for a role in a project, or in one of its workspaces.
    ProjectRoleDefault = "project_role_default", id ProjectRoleDefaultId {
        /// Project (cascade).
        project_id: ProjectId,
        /// Workspace, or none for every workspace (cascade).
        workspace_id: Option<WorkspaceId>,
        /// The role.
        role: ProjectRole,
        /// The agent (restrict).
        agent_id: AgentId,
        /// Order among agents for the same role.
        sort: i64,
    }
}
