#[path = "system_contrast.rs"]
mod system_contrast;
use gpui_kit::{
    component::{MotionTokens, Theme, ThemeMode},
    *,
};
use std::time::Duration;
pub(crate) use system_contrast::SystemContrast;

// Read the system setting only when appearance preferences are applied.
// An unavailable setting leaves the application preference in control.
#[cfg(windows)]
pub(crate) fn system_client_area_animations() -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    let mut enabled = 0i32; // Windows BOOL
    // GETCLIENTAREAANIMATION writes a BOOL to the caller-owned pointer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::from_mut(&mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    Some(enabled != 0)
}

#[cfg(not(windows))]
pub(crate) fn system_client_area_animations() -> Option<bool> {
    None
}

fn reduced_motion_requested(application: bool, system_animations: Option<bool>) -> bool {
    application || system_animations == Some(false)
}

// Keep the shell and native controls on the same palette as src/ui/styles.css.
// GPUI's accent is a hover surface, while MuseBench uses accent for focus and links.
fn apply_workspace_colors(theme: &mut Theme, mode: ThemeMode) {
    let dark = mode == ThemeMode::Dark;
    let tone = |night, day| Hsla::from(rgb(if dark { night } else { day }));
    let canvas = tone(0x181818, 0xfaf9f7);
    let sidebar = tone(0x1c1c1c, 0xf0efec);
    let surface = tone(0x242424, 0xffffff);
    let hover = tone(0x303030, 0xe5e4e0);
    let border = tone(0x303030, 0xdeddd8);
    let text = tone(0xececec, 0x282828);
    let secondary = tone(0x999999, 0x6e6d69);
    let accent = tone(0x75b3ff, 0x075bcd);
    let c = &mut theme.colors;
    c.background = canvas;
    c.foreground = text;
    c.sidebar = sidebar;
    c.sidebar_foreground = text;
    c.sidebar_border = border;
    c.sidebar_accent = hover;
    c.sidebar_accent_foreground = text;
    c.border = border;
    c.input = border;
    c.muted = surface;
    c.muted_foreground = secondary;
    c.popover = surface;
    c.popover_foreground = text;
    c.button = surface;
    c.button_foreground = text;
    c.button_hover = hover;
    c.accent = hover;
    c.accent_foreground = text;
    c.primary = accent;
    c.primary_foreground = canvas;
    c.button_primary = rgb(0x0866eb).into();
    c.button_primary_foreground = rgb(0xffffff).into();
    c.button_primary_hover = rgb(0x075bd1).into();
    c.button_primary_active = rgb(0x064fb5).into();
    c.link = accent;
    c.ring = accent;
}

pub(crate) fn apply_appearance_preferences(
    preferences: &serde_json::Map<String, serde_json::Value>,
    window: &mut Window,
    cx: &mut App,
) {
    let mode = match preferences.get("theme").and_then(|v| v.as_str()) {
        Some("dark") => ThemeMode::Dark,
        Some("light") => ThemeMode::Light,
        _ => ThemeMode::from(window.appearance()),
    };
    let contrast = SystemContrast::read();
    let reduced_motion = reduced_motion_requested(
        preferences.get("reducedMotion").and_then(|v| v.as_bool()) == Some(true),
        system_client_area_animations(),
    );
    // GPUI components and image playback also consult the application-level flag.
    cx.set_reduce_motion(reduced_motion);
    Theme::change(mode, Some(window), cx);
    Theme::update(cx, |theme| {
        apply_workspace_colors(theme, mode);
        if let Some(palette) = contrast {
            palette.apply(theme);
        }
        theme.font_family = if preferences.get("font").and_then(|v| v.as_str()) == Some("mono") {
            "Consolas"
        } else {
            "Segoe UI"
        }
        .into();
        theme.font_size = px(match preferences.get("textSize").and_then(|v| v.as_str()) {
            Some("small") => 12.,
            Some("large") => 16.,
            _ => 15.,
        });
        theme.motion = MotionTokens::default();
        if reduced_motion {
            theme.motion.duration_fast = Duration::ZERO;
            theme.motion.duration_normal = Duration::ZERO;
            theme.motion.duration_slow = Duration::ZERO;
            theme.motion.spring_control = gpui_kit::base::Spring::new(Duration::ZERO);
            theme.motion.spring_move = gpui_kit::base::Spring::new(Duration::ZERO);
            theme.motion.distance_short = rems(0.);
            theme.motion.distance_medium = rems(0.);
        }
    });
}

#[cfg(test)]
mod motion_tests {
    use super::reduced_motion_requested;

    #[test]
    fn either_preference_can_reduce_motion() {
        assert!(reduced_motion_requested(true, Some(true)));
        assert!(reduced_motion_requested(true, None));
        assert!(reduced_motion_requested(false, Some(false)));
        assert!(!reduced_motion_requested(false, Some(true)));
        assert!(!reduced_motion_requested(false, None));
    }
}
