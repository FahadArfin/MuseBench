//! Session/activity surface. Runtime controls and this view own independent facades.
use crate::{
    code_service::CodeServiceHandle,
    continuation_shell::{LifecycleBindings, NativeSurface},
    host_service::HostHandle,
    runtime_controls::{RuntimePanel, RuntimePanelKind},
};
use gpui_kit::*;
use musebench_core::code_state::CodeViewState;
#[allow(
    dead_code,
    reason = "Compatibility constructor retained; registered workspace uses native_surface_with_hooks"
)]
pub fn native_surface(
    host: &HostHandle,
    generation: &str,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    RuntimePanel::surface(
        CodeServiceHandle::new(host.clone(), generation.into()),
        CodeViewState::new(generation.into()),
        RuntimePanelKind::Activity,
        window,
        cx,
    )
}

pub fn native_surface_with_hooks(
    host: &HostHandle,
    generation: &str,
    lifecycle: &LifecycleBindings,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    RuntimePanel::surface_with_hooks(
        CodeServiceHandle::new(host.clone(), generation.into()),
        CodeViewState::new(generation.into()),
        RuntimePanelKind::Activity,
        lifecycle,
        window,
        cx,
    )
}
