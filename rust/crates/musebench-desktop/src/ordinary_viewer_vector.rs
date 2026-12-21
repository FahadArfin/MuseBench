//! Render static, self-contained SVG from the bytes approved by the document owner.
use super::Deadline;
use resvg::{tiny_skia, usvg};

pub(super) fn decode(bytes: &[u8], budget: &Deadline) -> Result<image::RgbaImage, &'static str> {
    const INVALID: &str = "The selected SVG drawing could not be rendered.";
    let source = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    let doc = usvg::roxmltree::Document::parse_with_options(
        source,
        usvg::roxmltree::ParsingOptions {
            nodes_limit: 100_000,
            ..Default::default()
        },
    )
    .map_err(|_| INVALID)?;
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    // Embedded rasters may be decoded by resvg. Bound their total expanded
    // dimensions before handing them to its renderer. Nested SVG has no grant.
    let remaining = std::sync::atomic::AtomicU64::new(16 * 1024 * 1024);
    let decode = usvg::ImageHrefResolver::default_data_resolver();
    options.image_href_resolver.resolve_data = Box::new(move |mime, data, opts| {
        if !matches!(
            mime,
            "image/png" | "image/jpeg" | "image/jpg" | "image/webp" | "image/gif"
        ) {
            return None;
        }
        let read = image::ImageReader::new(std::io::Cursor::new(data.as_slice()))
            .with_guessed_format()
            .ok()?;
        let (w, h) = read.into_dimensions().ok()?;
        let pixels = u64::from(w) * u64::from(h);
        if pixels == 0
            || remaining
                .fetch_update(
                    std::sync::atomic::Ordering::Relaxed,
                    std::sync::atomic::Ordering::Relaxed,
                    |n| n.checked_sub(pixels),
                )
                .is_err()
        {
            return None;
        }
        decode(mime, data, opts)
    });
    if doc.descendants().any(|n| n.has_tag_name("text")) {
        options.fontdb_mut().load_system_fonts();
    }
    budget.check()?;
    let tree = usvg::Tree::from_xmltree(&doc, &options).map_err(|_| INVALID)?;
    let (w, h) = (
        tree.size().width().ceil() as u32,
        tree.size().height().ceil() as u32,
    );
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16 * 1024 * 1024 {
        return Err("This SVG exceeds the preview pixel limit.");
    }
    budget.check()?;
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or(INVALID)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    budget.check()?;
    let mut image = image::RgbaImage::new(w, h);
    for (dst, src) in image.pixels_mut().zip(pixmap.pixels()) {
        let color = src.demultiply();
        *dst = image::Rgba([color.red(), color.green(), color.blue(), color.alpha()]);
    }
    Ok(image)
}
