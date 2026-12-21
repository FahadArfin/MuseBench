//! PrintWindow draws the GPUI surface; WebView2 owns a separate child surface.
use super::*;
use image::{DynamicImage, ImageFormat, ImageReader};
use std::{
    io::Cursor,
    sync::{
        mpsc, Mutex,
    },
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*};
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    UI::{
        WindowsAndMessaging::{GetClientRect, IsChild},
    },
};

#[derive(PartialEq, Eq, Clone, Copy)]
pub(super) struct Stamp {
    surface: usize,
    parent: isize,
    navigation: u64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    window_width: u32,
    window_height: u32,
}
pub(super) struct Layer {
    pub(super) stamp: Stamp,
    bytes: Vec<u8>,
}
pub(super) enum Scene {
    Shell,
    Browser(Surface),
    Unavailable,
}
pub(super) enum Captured {
    Shell,
    Browser(Layer),
}
pub(super) enum Message {
    Capture(Instant, Arc<()>, mpsc::SyncSender<Option<Captured>>),
    Current(Instant, Arc<()>, Option<Stamp>, mpsc::SyncSender<bool>),
}
pub(super) type Surface = (ICoreWebView2Controller, ICoreWebView2, u64);
fn geometry(owner: isize, (controller, web, navigation): &Surface) -> Option<Stamp> {
    use windows::core::Interface;
    unsafe {
        if !owned_visible(owner) {
            return None;
        }
        let root = HWND(owner as *mut _);
        let mut child = HWND::default();
        controller.ParentWindow(&mut child).ok()?;
        if child == root || !IsChild(root, child).as_bool() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(child, Some(&mut pid));
        if pid != std::process::id() || !IsWindowVisible(child).as_bool() {
            return None;
        }
        let mut visible = windows::core::BOOL::default();
        controller.IsVisible(&mut visible).ok()?;
        if !visible.as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        controller.Bounds(&mut rect).ok()?;
        let mut origin = POINT {
            x: rect.left,
            y: rect.top,
        };
        if !ClientToScreen(child, &mut origin).as_bool()
            || !ScreenToClient(root, &mut origin).as_bool()
        {
            return None;
        }
        let width = u32::try_from(rect.right.checked_sub(rect.left)?).ok()?;
        let height = u32::try_from(rect.bottom.checked_sub(rect.top)?).ok()?;
        let mut outer = RECT::default();
        GetClientRect(root, &mut outer).ok()?;
        let window_width = u32::try_from(outer.right).ok()?;
        let window_height = u32::try_from(outer.bottom).ok()?;
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || u64::from(width) * u64::from(height) > 16_777_216
            || origin.x >= outer.right
            || origin.y >= outer.bottom
            || i64::from(origin.x) + i64::from(width) <= 0
            || i64::from(origin.y) + i64::from(height) <= 0
        {
            return None;
        }
        Some(Stamp {
            surface: web.as_raw() as usize,
            parent: child.0 as isize,
            navigation: *navigation,
            x: origin.x,
            y: origin.y,
            width,
            height,
            window_width,
            window_height,
        })
    }
}
// A missing WebView callback must not permanently block every later capture.
 // Keep expired native requests counted until their callback is released. At
 // most two native requests may be outstanding, including abandoned ones.
 #[derive(Default)]
 struct Captures { next: u64, pending: Vec<(u64, Instant)> }
 impl Captures {
     fn reserve(&mut self, now: Instant, deadline: Instant) -> Option<u64> {
         if now >= deadline || self.pending.len() >= 2
             || self.pending.iter().any(|(_, until)| now < *until) { return None; }
         self.next = self.next.checked_add(1)?;
         self.pending.push((self.next, deadline));
         Some(self.next)
     }
     fn release(&mut self, id: u64) { self.pending.retain(|(key, _)| *key != id); }
 }
 static CAPTURES: Mutex<Captures> = Mutex::new(Captures { next: 0, pending: Vec::new() });
 struct CaptureLease(u64);
 impl Drop for CaptureLease {
     fn drop(&mut self) {
         if let Ok(mut captures) = CAPTURES.lock() { captures.release(self.0); }
     }
 }
 fn begin(
    owner: isize,
    target: Surface,
    deadline: Instant,
    reply: mpsc::SyncSender<Option<Captured>>,
) -> Option<()> {
    let stamp = geometry(owner, &target)?;
    let guard = CaptureLease(CAPTURES.lock().ok()?.reserve(Instant::now(), deadline)?);
    crate::retained_site_preview::pixels::capture(&target.1,deadline,move|bytes|{
        let _guard=guard;
        let _=reply.try_send(bytes.map(|bytes|Captured::Browser(Layer{stamp,bytes})));
    })
}
pub(super) fn serve(message: Message, owner: isize, scene: Scene) {
    match message {
        Message::Capture(deadline, _, reply) => {
            if Instant::now() < deadline {
                match scene {
                    Scene::Shell => {
                        let _ = reply.try_send(Some(Captured::Shell));
                        return;
                    }
                    Scene::Browser(target)
                        if begin(owner, target.clone(), deadline, reply.clone()).is_some() =>
                    {
                        return
                    }
                    _ => {}
                }
            }
            let _ = reply.try_send(None);
        }
        Message::Current(deadline, _, stamp, reply) => {
            let matches = Instant::now() < deadline
                && match (scene, stamp) {
                    (Scene::Shell, None) => true,
                    (Scene::Browser(target), Some(expected)) => {
                        geometry(owner, &target) == Some(expected)
                    }
                    _ => false,
                };
            let _ = reply.try_send(matches);
        }
    }
}

pub(super) fn capture(
    owner: isize,
    deadline: Instant,
    dispatcher: &async_channel::Sender<Message>,
) -> Option<Vec<u8>> {
    let ticket = Arc::new(());
    let (reply, ready) = mpsc::sync_channel(1);
    dispatcher
        .try_send(Message::Capture(deadline, ticket.clone(), reply))
        .ok()?;
    let captured = ready
        .recv_timeout(deadline.checked_duration_since(Instant::now())?)
        .ok()??;
    let shell = bounded_capture(owner, deadline)?;
    let (jpeg, stamp) = match captured {
        Captured::Shell => (shell, None),
        Captured::Browser(layer) => {
            let stamp = layer.stamp;
            (composite(&shell, layer)?, Some(stamp))
        }
    };
    let (reply, ready) = mpsc::sync_channel(1);
    dispatcher
        .try_send(Message::Current(deadline, ticket, stamp, reply))
        .ok()?;
    ready
        .recv_timeout(deadline.checked_duration_since(Instant::now())?)
        .ok()?
        .then_some(jpeg)
}
fn decoded(bytes: &[u8], expected: (u32, u32)) -> Option<image::RgbImage> {
    let reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    if reader.into_dimensions().ok()? != expected {
        return None;
    }
    Some(
        image::load_from_memory_with_format(bytes, ImageFormat::Jpeg)
            .ok()?
            .into_rgb8(),
    )
}
pub(super) fn composite(shell: &[u8], layer: Layer) -> Option<Vec<u8>> {
    let stamp = layer.stamp;
    let scale = 1.0f64
        .min(1400.0 / f64::from(stamp.window_width))
        .min(1200.0 / f64::from(stamp.window_height));
    let size = |v: u32| (f64::from(v) * scale).round().max(1.0) as u32;
    let mut base = decoded(shell, (size(stamp.window_width), size(stamp.window_height)))?;
    let pane = decoded(&layer.bytes, (stamp.width, stamp.height))?;
    let x = (f64::from(stamp.x) * scale).round() as i64;
    let y = (f64::from(stamp.y) * scale).round() as i64;
    let pane = if scale < 1.0 {
        image::imageops::resize(
            &pane,
            size(stamp.width),
            size(stamp.height),
            image::imageops::FilterType::Triangle,
        )
    } else {
        pane
    };
    image::imageops::replace(&mut base, &pane, x, y);
    let mut bytes = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 80)
        .encode_image(&DynamicImage::ImageRgb8(base))
        .ok()?;
    (bytes.len() <= 3 * 1024 * 1024 - 256).then_some(bytes)
}

 #[cfg(test)]
 mod capture_lease_tests {
     use super::*;
     #[::core::prelude::v1::test]
     fn abandoned_capture_is_bounded_and_late_release_is_specific() {
         let now = Instant::now();
         let first_end = now + std::time::Duration::from_millis(10);
         let second_end = first_end + std::time::Duration::from_millis(10);
         let mut captures = Captures::default();
         let first = captures.reserve(now, first_end).unwrap();
         assert!(captures.reserve(now, second_end).is_none());
         let second = captures.reserve(first_end, second_end).unwrap();
         captures.release(first);
         assert!(captures.reserve(first_end, second_end).is_none());
         let third = captures.reserve(second_end, second_end + std::time::Duration::from_millis(10)).unwrap();
         assert!(captures.reserve(second_end + std::time::Duration::from_millis(10), second_end + std::time::Duration::from_millis(20)).is_none());
         captures.release(second);
         captures.release(third);
         assert!(captures.pending.is_empty());
     }
 }
