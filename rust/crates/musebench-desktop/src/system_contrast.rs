//! Read the active Windows contrast theme without changing desktop settings.
use gpui_kit::{component::Theme, rgb, Hsla};
#[cfg(windows)]
use windows::Win32::{
    Graphics::Gdi::{
        GetSysColor, COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
        COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
    },
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        },
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct SystemContrast {
    paper: u32,
    ink: u32,
    button: u32,
    button_text: u32,
    highlight: u32,
    highlight_text: u32,
    link: u32,
}

impl SystemContrast {
    #[cfg(not(windows))]
    pub(crate) fn read() -> Option<Self> {
        None
    }

    #[cfg(windows)]
    pub(crate) fn read() -> Option<Self> {
        let size = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        let mut state = HIGHCONTRASTW {
            cbSize: size,
            ..Default::default()
        };
        // GETHIGHCONTRAST only writes to this correctly sized caller-owned structure.
        unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                size,
                Some(std::ptr::from_mut(&mut state).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .ok()?;
        if !state.dwFlags.contains(HCF_HIGHCONTRASTON) {
            return None;
        }
        let color = |index: SYS_COLOR_INDEX| unsafe { GetSysColor(index) };
        Some(Self {
            paper: color(COLOR_WINDOW),
            ink: color(COLOR_WINDOWTEXT),
            button: color(COLOR_BTNFACE),
            button_text: color(COLOR_BTNTEXT),
            highlight: color(COLOR_HIGHLIGHT),
            highlight_text: color(COLOR_HIGHLIGHTTEXT),
            link: color(COLOR_HOTLIGHT),
        })
    }

    pub(crate) fn apply(self, theme: &mut Theme) {
        let colors = &mut theme.colors;
        // Assign the same system role to every component state in its group.
        macro_rules! assign {
            ($color:expr; $($field:ident),+ $(,)?) => {{
                let value = colorref($color);
                $(colors.$field = value;)+
            }};
        }
        assign!(self.paper; background, muted, accordion, group_box, popover, list, list_even,
            list_head, list_hover, list_active, table, table_even, table_head, table_foot, table_hover,
            table_active, sidebar, tab_bar, tab_bar_segmented, title_bar, status_bar, description_list_label);
        assign!(self.ink; foreground, muted_foreground, group_box_foreground, popover_foreground,
            table_head_foreground, table_foot_foreground, sidebar_foreground, description_list_label_foreground,
            caret, border, input, ring, sidebar_border, title_bar_border, status_bar_border, window_border,
            table_row_border, list_active_border, table_active_border, scrollbar_thumb);
        assign!(self.button; accent, secondary, secondary_hover, secondary_active,
            button, button_hover, button_active, button_secondary, button_secondary_hover,
            button_secondary_active, button_danger, button_danger_hover, button_danger_active,
            button_warning, button_warning_hover, button_warning_active, button_success, button_success_hover,
            button_success_active, button_info, button_info_hover, button_info_active, tab);
        assign!(self.button_text; accent_foreground, secondary_foreground, button_foreground,
            button_secondary_foreground, button_danger_foreground, button_warning_foreground,
            button_success_foreground, button_info_foreground, tab_foreground);
        assign!(self.highlight; primary, primary_hover, primary_active, button_primary, button_primary_hover,
            button_primary_active, sidebar_accent, sidebar_primary, tab_active, selection, progress_bar);
        assign!(self.highlight_text; primary_foreground, button_primary_foreground, sidebar_accent_foreground,
            sidebar_primary_foreground, tab_active_foreground);
        assign!(self.link; link, link_hover, link_active);
    }
}

fn colorref(value: u32) -> Hsla {
    let [red, green, blue, _] = value.to_le_bytes();
    rgb(u32::from_be_bytes([0, red, green, blue])).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_palette_uses_configured_channel_order_and_control_pairs() {
        let mut theme = Theme::default();
        let palette = SystemContrast {
            paper: 0x431207,
            ink: 0xf0eae4,
            button: 0x352515,
            button_text: 0xabcdef,
            highlight: 0x132475,
            highlight_text: 0xcde9ff,
            link: 0x02cdab,
        };
        palette.apply(&mut theme);
        assert_eq!(theme.colors.background, Hsla::from(rgb(0x071243)));
        assert_eq!(theme.colors.table_head_foreground, colorref(palette.ink));
        assert_eq!(
            theme.colors.button_foreground,
            colorref(palette.button_text)
        );
        assert_eq!(
            theme.colors.button_primary_foreground,
            colorref(palette.highlight_text)
        );
        assert_eq!(theme.colors.link, colorref(palette.link));
    }
}
