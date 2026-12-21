use super::*;

pub(super) fn connection_mark(name: &str) -> AnyElement {
    use gpui_kit::{Image, ImageFormat, img};
    use std::sync::{Arc, OnceLock};
    macro_rules! mark {
        ($svg:expr) => {{
            static ICON: OnceLock<Arc<Image>> = OnceLock::new();
            let image = ICON.get_or_init(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Svg,
                    $svg.as_bytes().to_vec(),
                ))
            });
            img(image.clone())
                .size(px(28.))
                .flex_none()
                .into_any_element()
        }};
    }
    match name {
        "Google Drive" => mark!(include_str!(
            "../../../../src/ui/assets/connected-apps/google-drive-2020.svg"
        )),
        "Google Calendar" => mark!(include_str!(
            "../../../../src/ui/assets/connected-apps/google-calendar-2020.svg"
        )),
        "Gmail" => mark!(include_str!(
            "../../../../src/ui/assets/connected-apps/google-gmail-2020.svg"
        )),
        "Outlook Email" => mark!(
            include_str!("../../../../src/ui/assets/connected-apps/microsoftoutlook.svg")
                .replace("currentColor", "#218bfa")
        ),
        "OpenTable" => mark!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24" stroke="#ef5364" stroke-width="2" fill="none" stroke-linecap="round"><path d="M4 3v6q3 4 6 0V3M7 3v18M19 21V3q-5 2-5 11h5"/></svg>"##
        ),
        "Outlook Calendar" => mark!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="18" rx="3" fill="#1888ec"/><path d="M2 10h20M7 2v5M17 2v5M7 14h2m2 0h2m2 0h2M7 18h2m2 0h2" stroke="#ddf6ff" stroke-width="2"/></svg>"##
        ),
        "Google Contacts" => mark!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24"><circle cx="12" cy="12" r="11" fill="#4285f4"/><circle cx="12" cy="9" r="3.5" fill="white"/><path fill="white" d="M5 18q1-5 7-5t7 5q-7 6-14 0"/></svg>"##
        ),
        _ => mark!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24"><circle cx="16" cy="8" r="4" fill="#66cef9"/><rect x="10" y="13" width="13" height="7" rx="3" fill="#66cef9"/><circle cx="8" cy="9" r="4.5" fill="#1988ef"/><rect x="1" y="14" width="14" height="8" rx="4" fill="#1988ef"/></svg>"##
        ),
    }
}
