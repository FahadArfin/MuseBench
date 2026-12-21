use std::time::Instant;
use webview2_com::{CapturePreviewCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows::Win32::{
    System::Com::{STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET},
    UI::Shell::SHCreateMemStream,
};

// Services using the pixels must independently recheck their owner, navigation and geometry.
pub(crate) fn capture(
    web: &ICoreWebView2,
    deadline: Instant,
    done: impl FnOnce(Option<Vec<u8>>) + 'static,
) -> Option<()> {
    capture_format(web, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, deadline, done)
}

#[cfg(feature="standalone")]
pub(crate) fn capture_png(
    web: &ICoreWebView2,
    deadline: Instant,
    done: impl FnOnce(Option<Vec<u8>>) + 'static,
) -> Option<()> {
    capture_format(web, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, deadline, done)
}

fn capture_format(
    web: &ICoreWebView2,
    format: COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT,
    deadline: Instant,
    done: impl FnOnce(Option<Vec<u8>>) + 'static,
) -> Option<()> {
    // Called on the owning WebView2 UI apartment. The COM stream is
    // reference-counted; the completion handler owns a clone through its
    // invocation or release. Stat, Seek and Read use stack storage only
    // during synchronous calls on that same apartment.
    let stream = unsafe { SHCreateMemStream(None) }?;
    let read = stream.clone();
    let mut done = Some(done);
    unsafe {
        web.CapturePreview(
            format,
            &stream,
            &CapturePreviewCompletedHandler::create(Box::new(move |status| {
                let bytes = (|| {
                    status.ok()?;
                    if Instant::now() >= deadline {
                        return None;
                    }
                    let mut stat = STATSTG::default();
                    read.Stat(&mut stat, STATFLAG_NONAME).ok()?;
                    if !(4..=8 * 1024 * 1024).contains(&stat.cbSize) {
                        return None;
                    }
                    let mut bytes = vec![0; stat.cbSize as usize];
                    read.Seek(0, STREAM_SEEK_SET, None).ok()?;
                    let mut count = 0;
                    read.Read(
                        bytes.as_mut_ptr().cast(),
                        bytes.len() as u32,
                        Some(&mut count),
                    )
                    .ok()
                    .ok()?;
                    (count as usize == bytes.len()).then_some(bytes)
                })();
                if let Some(done) = done.take() {
                    done(bytes);
                }
                Ok(())
            })),
        )
        .ok()?;
    }
    Some(())
}
