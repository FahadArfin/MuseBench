// Shared local destination components used by the ordinary workspace.
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputState, Textarea, TextareaState},
    },
    prelude::FluentBuilder,
    *,
};
use musebench_bridge::HostError;

#[path = "ordinary_accessible_text.rs"]
mod accessible_text;
use accessible_text::accessible_message_chunks;

#[path = "ordinary_tool_groups.rs"]
mod tool_groups;
pub(crate) use tool_groups::{ToolGroup, TOOL_GROUPS};
#[path = "ordinary_sites_view.rs"]
pub(crate) mod sites;
#[path = "ordinary_sites_preview_view.rs"]
pub(crate) mod sites_preview;
#[path = "ordinary_spaces_view.rs"]
pub(crate) mod spaces;
mod reports {
    use gpui_kit::*;
    use serde_json::Value;
    include!("ordinary_finance_report.rs");
}
pub(crate) use reports::saved_report_details;
