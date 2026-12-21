//! Window-bound capture, never a desktop crop. PrintWindow may block, so the
//! caller moves its admission guard onto a dedicated worker until this returns.
#[cfg(windows)]
fn capture_pixels(raw: isize, client: bool) -> Result<Vec<u8>, &'static str> {
    use image::{codecs::png::PngEncoder, ImageEncoder};
    use std::{
        io::{self, Write},
        mem::size_of,
    };
    use windows::Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::*,
        Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
        UI::WindowsAndMessaging::*,
    };
    struct BoundedBytes(Vec<u8>);
    impl Write for BoundedBytes {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0.len().saturating_add(bytes.len()) > 3 * 1024 * 1024 - 256 {
                return Err(io::Error::other("capture-bounds"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    unsafe {
        let hwnd = HWND(raw as *mut _);
        let mut rect = RECT::default();
        let measure = |bounds: &mut RECT| {
            if client {
                GetClientRect(hwnd, bounds)
            } else {
                GetWindowRect(hwnd, bounds)
            }
        };
        measure(&mut rect).map_err(|_| "capture-window-unavailable")?;
        let (width, height) = capture_dimensions(rect.left, rect.top, rect.right, rect.bottom)?;
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        validate_capture_window(
            IsWindowVisible(hwnd).as_bool(),
            IsIconic(hwnd).as_bool(),
            pid == std::process::id(),
            width,
            height,
        )?;
        // This worker owns the memory DC and DIB until cleanup below. The
        // borrowed HWND is revalidated after PrintWindow; bits is valid only
        // while the DIB lives and is never returned or shared with another thread.
        let dc = CreateCompatibleDC(None);
        if dc.0.is_null() {
            return Err("capture-failed");
        }
        let mut bits = std::ptr::null_mut();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) => bitmap,
            Err(_) => {
                let _ = DeleteDC(dc);
                return Err("capture-failed");
            }
        };
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let result = (|| {
            if old.0.is_null() || old.0 as isize == -1 || bits.is_null() {
                return Err("capture-failed");
            }
            std::ptr::write_bytes(bits.cast::<u8>(), 0, width as usize * height as usize * 4);
            // HWND is the sole source. PW_RENDERFULLCONTENT asks DWM-backed windows
            // to render their content; this is not a guarantee of GPU support.
            if !PrintWindow(
                hwnd,
                dc,
                PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT | u32::from(client)),
            )
            .as_bool()
            {
                return Err("capture-unsupported");
            }
            let mut after = RECT::default();
            measure(&mut after).map_err(|_| "capture-window-unavailable")?;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let (after_width, after_height) = capture_dimensions(after.left, after.top, after.right, after.bottom)?;
            validate_capture_window(
                IsWindowVisible(hwnd).as_bool(),
                IsIconic(hwnd).as_bool(),
                pid == std::process::id(),
                after_width,
                after_height,
            )?;
            if after_width != width || after_height != height {
                return Err("capture-window-changed");
            }
            let pixels = std::slice::from_raw_parts_mut(
                bits.cast::<u8>(),
                width as usize * height as usize * 4,
            );
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            if pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel == &pixels[..4])
            {
                return Err("capture-unsupported");
            }
            let mut output = BoundedBytes(Vec::new());
            if client {
                let source =
                    image::RgbaImage::from_raw(width as u32, height as u32, pixels.to_vec())
                        .ok_or("capture-encoding-failed")?;
                let ratio = 1.0_f64
                    .min(1400.0 / f64::from(width))
                    .min(1200.0 / f64::from(height));
                let w = (f64::from(width) * ratio).round().max(1.0) as u32;
                let h = (f64::from(height) * ratio).round().max(1.0) as u32;
                let image = image::DynamicImage::ImageRgba8(source);
                let image = if ratio < 1.0 {
                    image.resize_exact(w, h, image::imageops::FilterType::Triangle)
                } else {
                    image
                };
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, 80)
                    .encode_image(&image.to_rgb8())
                    .map_err(|_| "capture-encoding-failed")?;
                return Ok(output.0);
            }
            PngEncoder::new(&mut output)
                .write_image(
                    pixels,
                    width as u32,
                    height as u32,
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|_| "capture-encoding-failed")?;
            Ok(output.0)
        })();
        // old is borrowed from the DC, never deleted. Destroy the DC before
        // the owned bitmap even if restoring the selection fails.
        let restored = if !old.0.is_null() && old.0 as isize != -1 {
            let previous = SelectObject(dc, old);
            !previous.0.is_null() && previous.0 as isize != -1
        } else {
            true
        };
        let dc_deleted = DeleteDC(dc).as_bool();
        let bitmap_deleted = DeleteObject(HGDIOBJ(bitmap.0)).as_bool();
        if !restored || !dc_deleted || !bitmap_deleted {
            return Err("capture-cleanup-failed");
        }
        result
    }
}
#[cfg(any(windows, test))]
fn capture_dimensions(left: i32, top: i32, right: i32, bottom: i32) -> Result<(i32, i32), &'static str> {
    Ok((right.checked_sub(left).ok_or("capture-bounds")?,
        bottom.checked_sub(top).ok_or("capture-bounds")?))
}

#[cfg(test)]
mod capture_dimension_tests {
    use super::capture_dimensions;

    #[::core::prelude::v1::test]
    fn extreme_window_coordinates_fail_without_overflow() {
        assert_eq!(capture_dimensions(i32::MIN, 0, i32::MAX, 1), Err("capture-bounds"));
        assert_eq!(capture_dimensions(-10, -20, 30, 40), Ok((40, 60)));
    }
}
#[cfg(windows)]
pub fn capture(raw: isize) -> Result<Vec<u8>, &'static str> {
    capture_pixels(raw, false)
}
#[cfg(windows)]
pub fn capture_client_jpeg(raw: isize) -> Result<Vec<u8>, &'static str> {
    capture_pixels(raw, true)
}
#[cfg(not(windows))]
pub fn capture(_: isize) -> Result<Vec<u8>, &'static str> {
    Err("capture-platform-unavailable")
}

pub fn validate_capture_window(
    visible: bool,
    minimized: bool,
    owned: bool,
    width: i32,
    height: i32,
) -> Result<(), &'static str> {
    if !visible || minimized || !owned {
        return Err("capture-window-unavailable");
    }
    if width <= 0
        || height <= 0
        || width > 8192
        || height > 8192
        || i64::from(width) * i64::from(height) > 16_777_216
    {
        return Err("capture-bounds");
    }
    Ok(())
}
