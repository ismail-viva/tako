//! `prompt_template`: text templates for prompts Tako sends.

use tako_core::ids::{ProjectId, PromptTemplateId};
use tako_core::status::PromptTemplateKind;

use super::table_row;

table_row! {
    /// One template. No project means global.
    PromptTemplate = "prompt_template", id PromptTemplateId {
        /// Project, or none for global (cascade).
        project_id: Option<ProjectId>,
        /// What the template is for.
        kind: PromptTemplateKind,
        /// Name, unique per project, kind.
        name: String,
        /// Template body.
        body: String,
        /// Shipped with Tako.
        is_builtin: bool,
    }
}
